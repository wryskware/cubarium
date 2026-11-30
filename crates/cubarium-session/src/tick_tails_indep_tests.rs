//! TICK-TAILS-TESTS: independent tests of the tick schedule (`cubarium_voxel::cadence` and its
//! users), the sparse copy of the free water, and the publication's plant walk on demand.
//! Expectations come from the package's requirements and hand-worked cases, not from what the
//! code prints.
use super::*;
use crate::watch::{PatchBox, WatchBook, WatchConfig};
use cubarium_voxel::water_journal::{COPY_BLOCK, FreeWater, sparse_copy};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Material};
use cubarium_voxel_flora::{FloraConfig, Species};

// --- The phase table, as a law over every period and phase ----------------------------------

/// For every period (the smallest, 1 and 2, and ones that do not divide 20) and every phase
/// (also past the period): exactly one phase tick in every run of `every` consecutive ticks,
/// `next_on_phase` is the first phase tick strictly after, and `period_of` turns over on
/// exactly the phase ticks. Brute force over the definition `tick ≡ phase (mod every)`.
#[test]
fn tick_tails_indep_a_phase_takes_exactly_one_tick_of_every_period_for_any_period() {
    use cubarium_voxel::cadence::{next_on_phase, on_phase, period_of};
    for every in 1..=45u64 {
        for phase in 0..2 * every + 3 {
            let horizon = 6 * every + 7;
            let hits: Vec<u64> = (0..horizon).filter(|&t| on_phase(t, every, phase)).collect();
            // Independent statement of the definition.
            assert!(hits.iter().all(|&t| t % every == phase % every), "every {every} phase {phase}: {hits:?}");
            // Exactly one in each window of `every` consecutive ticks, wherever it starts.
            for start in 0..horizon - every {
                let n = (start..start + every).filter(|&t| on_phase(t, every, phase)).count();
                assert_eq!(n, 1, "every {every} phase {phase}: {n} runs in [{start}, {})", start + every);
            }
            for t in 0..horizon {
                let next = (t + 1..).find(|&u| u % every == phase % every).unwrap();
                assert_eq!(next_on_phase(t, every, phase), next, "next after {t}, every {every} phase {phase}");
                let turns = period_of(t + 1, every, phase) != period_of(t, every, phase);
                assert_eq!(turns, (t + 1) % every == phase % every, "period turn at {}, every {every} phase {phase}", t + 1);
                assert!(period_of(t + 1, every, phase) - period_of(t, every, phase) <= 1, "a period is never skipped");
            }
        }
    }
}

// --- The slow water's schedule across a save -------------------------------------------------

fn tiny_world(slow_water_every: u32) -> World {
    let mut w = World::empty(cubarium_voxel::Config {
        width: 8,
        height: 6,
        depth: 4,
        voxel_m: 0.25,
        rain_m_per_s: 0.0,
        slow_water_every,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..Default::default()
    });
    for x in 0..8 {
        for z in 0..4 {
            w.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
        }
    }
    w
}

/// A world saved at every residue of its slow water period and loaded runs the slow water
/// phases on exactly the ticks the never-saved world does, and the never-saved world runs
/// them once in every period: at the default period, at ones that do not divide 20, at the
/// smallest (1 and 2), and with water every 3 ticks (the period is then counted in water
/// steps: once in every `3 × slow_water_every` ticks).
#[test]
fn tick_tails_indep_the_slow_water_keeps_its_ticks_across_a_save_at_every_residue() {
    for (slow_every, water_every) in [(20u32, 1u32), (7, 1), (13, 1), (1, 1), (2, 1), (7, 3)] {
        let period = u64::from(slow_every * water_every);
        let horizon = 4 * period + 5;
        let mut world = tiny_world(slow_every);
        world.set_water_every(water_every);
        let mut due = Vec::new();
        let mut saves = Vec::new();
        for _ in 0..horizon {
            saves.push(world.save());
            due.push(world.slow_water_due());
            world.step();
        }
        for start in 0..horizon - period {
            let runs = (start..start + period).filter(|&t| due[t as usize]).count();
            assert_eq!(runs, 1, "slow every {slow_every}, water every {water_every}: {runs} runs in [{start}, {})", start + period);
        }
        for t in 0..2 * period {
            let mut loaded = World::load(&saves[t as usize]).expect("the save loads");
            loaded.set_water_every(water_every);
            assert_eq!(loaded.tick(), t);
            for u in t..t + 2 * period {
                assert_eq!(
                    loaded.slow_water_due(),
                    due[u as usize],
                    "slow every {slow_every}, water every {water_every}: saved at {t}, tick {u} differs"
                );
                loaded.step();
            }
        }
    }
}

/// The module table's claim that the plant slices take the odd ticks and the slow water an
/// even residue of its own, read on the tick each piece actually reads: the world's tick at
/// the start of the step, for both (the plant clock reads the tick the water read). Explicit
/// settings equal to the table's: plant step every 40 ticks in 20 slices, slow water every 20.
#[test]
fn tick_tails_indep_the_plant_slices_and_the_slow_water_never_share_a_step() {
    let mut world = tiny_world(20);
    let mut config = FloraConfig::for_voxel_size(0.25);
    config.step_every = 40;
    config.plant_slices = 20;
    config.groundcover_field = false;
    let mut flora = Flora::new(config);
    let (mut slices, mut slow, mut shared) = (0, 0, Vec::new());
    for _ in 0..80 {
        let n = world.tick();
        let slice = flora.begin_planned_clocked(&world, 1).is_some();
        let water = world.slow_water_due();
        slices += usize::from(slice);
        slow += usize::from(water);
        if slice && water {
            shared.push(n);
        }
        world.advance_tick();
    }
    assert_eq!(slices, 40, "fixture: one plant slice every other tick");
    assert_eq!(slow, 4, "fixture: the slow water once in 20 ticks");
    assert!(shared.is_empty(), "the plant slices and the slow water share the steps that start at world ticks {shared:?}");
}

// --- The sparse copy of the free water -------------------------------------------------------

/// A small xorshift: the cases are drawn the same on every run.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

fn same_bits(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// `sparse_copy` is a plain copy bit for bit: all dry, all wet, water only in the first or
/// the last cell, on either side of a block boundary, lengths that are not a multiple of the
/// block, and a block whose only set bits are a negative zero, a subnormal or a NaN with a
/// payload, plus seeded random sparse arrays with any of those values.
#[test]
fn tick_tails_indep_the_sparse_copy_is_a_plain_copy_bit_for_bit() {
    let b = COPY_BLOCK;
    let nan = f64::from_bits(0x7ff8_0000_dead_beef);
    let specials = [-0.0, f64::from_bits(1), f64::MIN_POSITIVE / 8.0, nan, -nan, f64::INFINITY, 1e-300, 0.75];
    let mut cases: Vec<Vec<f64>> = vec![Vec::new(), vec![0.0], vec![-0.0], vec![nan]];
    for n in [1, b - 1, b, b + 1, 2 * b, 5 * b + 7] {
        cases.push(vec![0.0; n]);
        cases.push(vec![0.5; n]);
        let mut first = vec![0.0; n];
        first[0] = 1.0;
        cases.push(first);
        let mut last = vec![0.0; n];
        last[n - 1] = 2.0;
        cases.push(last);
    }
    for at in [b - 1, b, 2 * b - 1, 2 * b] {
        for v in specials {
            // The value alone in its block (the other blocks dry).
            let mut c = vec![0.0; 3 * b + 5];
            c[at] = v;
            cases.push(c);
        }
    }
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..200 {
        let n = rng.below(6 * b as u64) as usize;
        let mut c = vec![0.0; n];
        let wet = rng.below(12);
        for _ in 0..wet {
            if n == 0 {
                break;
            }
            let i = rng.below(n as u64) as usize;
            c[i] = match rng.below(4) {
                0 => specials[rng.below(specials.len() as u64) as usize],
                _ => f64::from_bits(rng.next()),
            };
        }
        cases.push(c);
    }
    for (k, cells) in cases.iter().enumerate() {
        let copy = sparse_copy(cells);
        assert!(same_bits(&copy, cells), "case {k} (length {}): the copy differs", cells.len());
        let water = FreeWater::from(cells.clone());
        assert!(same_bits(&water.clone(), cells), "case {k}: the clone of the free water differs");
    }
}

/// A world's copy (what a save takes) holds its own water: water added to the copy does not
/// show in the original, nor the original's in the copy; and before that the copy is equal to
/// the original whole, its water's journal included.
#[test]
fn tick_tails_indep_a_copy_of_the_world_owns_its_water() {
    let mut world = tiny_world(20);
    let cell = 0.25f64.powi(3);
    world.apply(WorldCommand::AddWater { x: 1, y: 1, z: 1, volume_m3: cell * 0.5 });
    let original: Vec<f64> = world.view().free.to_vec();
    let mut copy = world.clone();
    assert!(copy.save() == world.save(), "the copy is the world, whole");
    assert!(same_bits(copy.view().free, &original));
    copy.apply(WorldCommand::AddWater { x: 6, y: 1, z: 2, volume_m3: cell * 0.5 });
    world.apply(WorldCommand::AddWater { x: 3, y: 1, z: 3, volume_m3: cell * 0.25 });
    // The cells each side changed from the shared start: one each, and not the same one.
    let changed = |w: &World| -> Vec<usize> {
        w.view().free.iter().zip(&original).enumerate().filter(|(_, (a, b))| a.to_bits() != b.to_bits()).map(|(i, _)| i).collect()
    };
    let (mine, theirs) = (changed(&world), changed(&copy));
    assert_eq!(mine.len(), 1, "the original changed only where it was given water: {mine:?}");
    assert_eq!(theirs.len(), 1, "the copy changed only where it was given water: {theirs:?}");
    assert_ne!(mine, theirs, "each side's new water is its own");
}

// --- The observer's publication schedule ----------------------------------------------------

fn observed_world() -> (World, Flora, Fauna) {
    (tiny_world(20), Flora::new(FloraConfig::for_voxel_size(0.25)), Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()))
}

fn controls() -> Controls {
    Controls { speed: 1.0, paused: false, min_speed: MIN_SPEED, max_speed: MAX_SPEED }
}

/// Two observers whose first publications fall on different ticks publish on the same ticks
/// afterwards: the ticks with `tick ≡ PUBLISH (mod every)`, once each, for periods of 1, 2,
/// 7, 20 and 30 ticks (the wall minimum out of the way).
#[test]
fn tick_tails_indep_publications_fall_on_the_phase_ticks_whatever_tick_they_began() {
    let phase = cubarium_voxel::cadence::PUBLISH;
    for sim_s in [0.05, 0.1, 0.35, 1.0, 1.5] {
        let every = cubarium_voxel::ticks_at_least_one(sim_s);
        let cadence = Cadence { sim_s, min_wall_s: 0.0, paused_wall_s: 1.0 };
        let (mut world, flora, fauna) = observed_world();
        let base = Instant::now();
        let (start_a, start_b) = (0u64, 13u64);
        let mut a: Option<Observer> = None;
        let mut b: Option<Observer> = None;
        let (mut ticks_a, mut ticks_b) = (Vec::new(), Vec::new());
        let horizon = 6 * every + 40;
        while world.tick() <= horizon {
            let t = world.tick();
            let now = base + Duration::from_millis(t * 10);
            if t == start_a {
                a = Some(Observer::new("a", cadence));
            }
            if t == start_b {
                b = Some(Observer::new("b", cadence));
            }
            for (o, ticks) in [(&mut a, &mut ticks_a), (&mut b, &mut ticks_b)] {
                if let Some(o) = o.as_mut()
                    && o.due(t, now, false)
                {
                    o.publish(&world, &flora, &fauna, controls(), now);
                    ticks.push(t);
                }
            }
            world.step();
            for o in [&mut a, &mut b].into_iter().flatten() {
                o.after_tick(&world, &fauna, 1);
            }
        }
        let expect = |first: u64| -> Vec<u64> {
            std::iter::once(first).chain((first + 1..=horizon).filter(|t| t % every == phase % every)).collect()
        };
        assert_eq!(ticks_a, expect(start_a), "period {every}: observer a");
        assert_eq!(ticks_b, expect(start_b), "period {every}: observer b");
    }
}

/// At high sim speed the publication waits for its wall minimum: however many periods turn
/// over within it, nothing is due; once it has passed one is due within a period (never
/// starved); and the one after that again waits the wall minimum.
#[test]
fn tick_tails_indep_a_publication_keeps_its_wall_minimum_at_high_speed() {
    let cadence = Cadence { sim_s: 1.0, min_wall_s: 0.5, paused_wall_s: 1.0 };
    let every = cubarium_voxel::ticks_at_least_one(cadence.sim_s);
    let (mut world, flora, fauna) = observed_world();
    let mut o = Observer::new("wall", cadence);
    let t0 = Instant::now();
    assert!(o.due(world.tick(), t0, false));
    o.publish(&world, &flora, &fauna, controls(), t0);
    let step = |world: &mut World, o: &mut Observer| {
        world.step();
        o.after_tick(world, &fauna, 1);
    };
    // Five periods of ticks inside 0.4 wall seconds.
    for _ in 0..5 * every {
        step(&mut world, &mut o);
        assert!(!o.due(world.tick(), t0 + Duration::from_millis(400), false), "tick {}: due inside the wall minimum", world.tick());
    }
    let w1 = t0 + Duration::from_millis(600);
    let mut published = None;
    for _ in 0..every {
        step(&mut world, &mut o);
        if o.due(world.tick(), w1, false) {
            o.publish(&world, &flora, &fauna, controls(), w1);
            published = Some(world.tick());
            break;
        }
    }
    let p = published.expect("a publication within a period of the wall minimum passing");
    for _ in 0..3 * every {
        step(&mut world, &mut o);
        assert!(!o.due(world.tick(), w1 + Duration::from_millis(400), false), "tick {} (last at {p}): due inside the wall minimum", world.tick());
    }
}

// --- The plant walk on demand: the watch book ------------------------------------------------

/// A sites-free publication that was in flight when a watch was registered (it reaches the
/// book after the watch, sampled against fetched sites) never empties the watch's answer, and
/// the next publication with sites is sampled.
#[test]
fn tick_tails_indep_a_sites_free_publication_landing_after_a_watch_never_empties_it() {
    use crate::watch_tests::{at, plant};
    let mut book = WatchBook::default();
    book.configure(WatchConfig { sample_period_s: 1.0, ..WatchConfig::default() }).unwrap();
    book.publish_sites(&at(0.0, Vec::new()), None);
    let args = json!({"box": {"min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0]}, "label": "grove"});
    let fetched = [plant(0.5, "lanternberry", 3.0), plant(2.5, "lanternberry", 50.0)];
    let first = book.patch_with(&args, &at(1.0, Vec::new()), &fetched).unwrap();
    assert_eq!(first["stock_now"]["lanternberry"]["organic"], json!(3.0), "only the site inside the box: {first}");
    // The publication made before the watch, without sites, lands now.
    book.publish_sites(&at(1.0, Vec::new()), None);
    assert!(!book.plants_fresh());
    let again = book.patch(&args, &at(1.0, Vec::new())).unwrap();
    assert_eq!(again["stock_now"]["lanternberry"]["organic"], json!(3.0), "the answer is the fetched stock, not empty: {again}");
    book.publish_sites(&at(5.0, Vec::new()), Some(vec![plant(0.5, "lanternberry", 2.0)]));
    let later = book.patch(&args, &at(5.0, Vec::new())).unwrap();
    assert_eq!(later["stock_now"]["lanternberry"]["organic"], json!(2.0), "the next publication with sites is sampled: {later}");
}

// --- The plant walk on demand: the loop, by count --------------------------------------------

/// A strip of soil with three plant stands at x = 0.75, 1.5 and 2.25 m (cells 3, 6, 9 of
/// 0.25 m), no day clock and no rain.
fn stands() -> Prepared {
    let mut world = World::empty(cubarium_voxel::Config {
        width: 32,
        height: 12,
        depth: 4,
        voxel_m: 0.25,
        rain_m_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..Default::default()
    });
    for x in 0..32 {
        for z in 0..4 {
            world.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let mut flora = Flora::new(FloraConfig::for_voxel_size(0.25));
    for (x, species) in SEEDED {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x, z: 1, species, wood }), "fixture: {species:?} seeds");
    }
    Prepared {
        world,
        flora,
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "tick tails indep".into(),
        exec: SimParams { threads: 1, ..Default::default() },
    }
}

const SEEDED: [(i64, Species); 3] = [(3, Species::Springturf), (6, Species::Lanternberry), (9, Species::Bloomcrown)];

fn stands_box() -> Value {
    json!({"box": {"min": [0.0, 0.0, 0.0], "max": [4.0, 3.0, 1.0]}, "label": "stands"})
}

/// The real stock: each seeded species is in the box's `stock_now` with standing wood.
fn assert_real_stock(report: &Value) {
    for (_, s) in SEEDED {
        let wood = report["stock_now"][s.name()]["wood"].as_f64();
        assert!(wood.is_some_and(|w| w > 0.0), "{s:?}'s stand in the patch's stock: {report}");
    }
}

fn walks(session: &Session) -> u64 {
    session.shared.plant_walks.load(Ordering::SeqCst)
}

/// The walks follow the watches, by count: two watches, one removed, still walking; both
/// removed, not; a watch held when the world is replaced goes with it, and the new world's
/// publications walk nothing.
#[test]
fn tick_tails_indep_the_walks_stop_with_the_last_watch_and_with_the_world() {
    let options = SessionOptions { feed: false, speed: 1.0, ..SessionOptions::default() };
    let session = Session::new(options.clone());
    let (out, reader) = mpsc::channel();
    let mut host = Loop::new(options, out, session.shared.clone());
    host.install(stands(), 0);
    let drain = |session: &Session| {
        let messages: Vec<ToReader> = reader.try_iter().collect();
        let (tx, rx) = mpsc::channel();
        for m in messages {
            tx.send(m).unwrap();
        }
        drop(tx);
        ingest_main(rx, &session.shared, 64);
    };
    drain(&session);
    let (tx, rx) = mpsc::channel();
    assert!(host.handle(ToSim::Plants(tx)));
    let fresh = rx.try_recv().unwrap().unwrap();
    let register = |key: &str, max_x: f64| {
        let bounds = PatchBox { min: [0.0, 0.0, 0.0], max: [max_x, 3.0, 1.0] };
        let mut h = session.shared.hub.lock().unwrap();
        h.watches.register_with(key.into(), bounds, key.into(), true, &fresh.snapshot, Some(&fresh.plants)).unwrap();
    };
    register("store:a", 4.0);
    register("store:b", 2.0);
    drain(&session);
    let w0 = walks(&session);
    host.publish(true);
    assert_eq!(walks(&session), w0 + 1, "two watches: walked");
    session.shared.hub.lock().unwrap().watches.remove("store:a");
    host.publish(true);
    assert_eq!(walks(&session), w0 + 2, "one watch left: still walked");
    session.shared.hub.lock().unwrap().watches.remove("store:b");
    host.publish(true);
    assert_eq!(walks(&session), w0 + 2, "no watch: not walked");
    drain(&session);

    register("store:c", 4.0);
    host.publish(true);
    assert_eq!(walks(&session), w0 + 3, "watched again: walked");
    drain(&session);
    host.install(stands(), 0);
    drain(&session);
    let w1 = walks(&session);
    for _ in 0..3 {
        host.publish(true);
    }
    assert_eq!(walks(&session), w1, "the replaced world's watch is gone: the new world's publications walk nothing");
}

// --- The plant walk on demand: a real session ------------------------------------------------

/// Wait (bounded) until `done` holds of the session.
fn until(session: &Session, what: &str, secs: u64, done: impl Fn(&Session) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !done(session) {
        assert!(Instant::now() < deadline, "timed out waiting until {what}: {:?}", session.status());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn published_seq(session: &Session) -> u64 {
    let h = session.shared.hub.lock().unwrap();
    if h.generation == session.status().generation { h.snapshot.as_ref().map_or(0, |s| s.seq) } else { 0 }
}

fn running_session(speed: f64) -> Session {
    let session = Session::new(SessionOptions { feed: false, speed, ..SessionOptions::default() });
    session.install(stands());
    until(&session, "the world runs", 20, |s| {
        let st = s.status();
        st.running && st.generation == 1
    });
    session
}

/// On a running session with no watch, publications walk no plant site (count, over several
/// natural publications); a patch query then answers with the real stock (it is answered
/// within its bounded wait, or it would be an error); a box with no stand holds none; and
/// from then on the natural publications walk the sites for the watch.
#[test]
fn tick_tails_indep_a_patch_query_on_a_running_session_answers_with_the_real_stock() {
    let session = running_session(4.0);
    until(&session, "three publications", 30, |s| published_seq(s) >= 3);
    assert_eq!(walks(&session), 0, "no watch: no publication walked the plants");
    assert!(!session.shared.plants_wanted.load(Ordering::SeqCst));

    let report = session.query("patch", &stands_box()).expect("the patch query answers");
    assert_real_stock(&report);
    let empty = session
        .query("patch", &json!({"box": {"min": [7.0, 0.0, 0.0], "max": [7.9, 3.0, 1.0]}, "label": "bare"}))
        .expect("the bare patch answers");
    assert_eq!(empty["stock_now"], json!({}), "no stand in the bare box: {empty}");
    assert!(session.shared.plants_wanted.load(Ordering::SeqCst), "the patch is a watch");
    // The fetches' own publications may still be on their way to the hub, so the hub's
    // sequence number is no clock here: count the loop's walks themselves.
    let w = walks(&session);
    until(&session, "the natural publications walk the plants while a patch is watched", 30, |s| walks(s) >= w + 2);
}

/// The store watch's registration on a running session with no earlier watch fetches the
/// sites (one walk) and holds the watch.
#[test]
fn tick_tails_indep_a_store_watch_with_no_earlier_watch_fetches_the_sites() {
    let session = running_session(4.0);
    until(&session, "a publication", 30, |s| published_seq(s) >= 1);
    assert_eq!(walks(&session), 0);
    let bounds = PatchBox { min: [0.0, 0.0, 0.0], max: [4.0, 3.0, 1.0] };
    session.watch_store("pantry", bounds, "pantry").expect("the store watch registers");
    assert!(walks(&session) >= 1, "the registration fetched the sites");
    assert!(session.shared.plants_wanted.load(Ordering::SeqCst));
    // The same box asked as a patch now reads the book's fresh sites or fetches: real stock.
    assert_real_stock(&session.query("patch", &stands_box()).unwrap());
}

/// Paused, the query still answers with the real stock; with the world closed, and with the
/// session shut down, it fails, and never hangs (each answer inside the five-second wait).
#[test]
fn tick_tails_indep_the_plant_fetch_answers_or_fails_within_its_bound_when_paused_or_stopped() {
    let session = running_session(1.0);
    until(&session, "a publication", 30, |s| published_seq(s) >= 1);
    session.command(cubarium_observatory::Command::Pause);
    until(&session, "paused", 20, |s| s.status().paused);
    let at = Instant::now();
    let report = session.query("patch", &stands_box()).expect("a paused world still answers");
    assert_real_stock(&report);
    assert!(at.elapsed() < Duration::from_secs(6), "answered within its bound: {:?}", at.elapsed());

    session.close();
    until(&session, "closed", 20, |s| !s.status().running);
    // The loop reports "not running" before the reader thread has dropped the closed world's
    // snapshot (`ToReader::Closed` is handled on that thread), so for a moment a patch still
    // answers from it. Wait for the reader, bounded, then ask: from then on it must fail.
    let small = json!({"box": {"min": [0.0, 0.0, 0.0], "max": [2.0, 3.0, 1.0]}});
    until(&session, "the closed world's snapshot dropped", 20, |s| s.query("patch", &small).is_err());
    let at = Instant::now();
    let closed = session.query("patch", &small);
    assert!(closed.is_err(), "no world, no stock: {closed:?}");
    assert!(at.elapsed() < Duration::from_secs(6), "failed within its bound: {:?}", at.elapsed());

    session.stopper().shutdown();
    let at = Instant::now();
    let gone = session.query("patch", &stands_box());
    assert!(gone.is_err(), "a stopped loop answers nothing: {gone:?}");
    assert!(at.elapsed() < Duration::from_secs(6), "failed within its bound: {:?}", at.elapsed());
}

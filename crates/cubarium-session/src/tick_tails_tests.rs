//! TICK-TAILS, session level: a publication walks the plants only while something watches (and
//! a new watch still gets the sites of the publication it is sampled against); a save taken
//! while the world runs holds exactly one tick's state; and the periodic pieces' schedule, by
//! count, before and after.
use super::*;
use crate::watch::{PatchBox, WatchConfig};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Material};
use cubarium_voxel_flora::{FloraConfig, Species};

/// A strip of soil with three plant stands and a pool of free water, and no clock reading the
/// wall (so two runs of it step alike).
fn prepared() -> Prepared {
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
    for x in 20..24 {
        world.apply(WorldCommand::AddWater { x, y: 2, z: 1, volume_m3: 0.25f64.powi(3) * 0.8 });
    }
    let mut flora = Flora::new(FloraConfig::for_voxel_size(0.25));
    for (x, species) in [(3, Species::Springturf), (6, Species::Lanternberry), (9, Species::Bloomcrown)] {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x, z: 1, species, wood }), "fixture: {species:?} seeds");
    }
    Prepared {
        world,
        flora,
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "tick tails".into(),
        exec: SimParams { threads: 1, ..Default::default() },
    }
}

fn host(speed: f64) -> (Loop, Session, Receiver<ToReader>) {
    let options = SessionOptions { feed: false, speed, ..SessionOptions::default() };
    let session = Session::new(options.clone());
    let (out, reader) = mpsc::channel();
    let mut host = Loop::new(options, out, session.shared.clone());
    host.install(prepared(), 0);
    (host, session, reader)
}

/// The publications the loop sent since the last call, by whether they carried plant sites.
fn publications(reader: &Receiver<ToReader>, keep: &mut Vec<ToReader>) -> (usize, usize) {
    let (mut with, mut without) = (0, 0);
    while let Ok(m) = reader.try_recv() {
        if let ToReader::Publication(_, plants) = &m {
            if plants.is_some() {
                with += 1;
            } else {
                without += 1;
            }
        }
        keep.push(m);
    }
    (with, without)
}

/// Deliver `messages` to the session's hub, as its ingest thread would.
fn ingest(session: &Session, messages: Vec<ToReader>) {
    let (tx, rx) = mpsc::channel();
    for m in messages {
        tx.send(m).unwrap();
    }
    drop(tx);
    ingest_main(rx, &session.shared, 64);
}

/// With no watch, no publication walks the plants; a watch's registration fetches the sites
/// from the loop (a publication made then, which carries them), and from then on every
/// publication walks them, until the last watch goes.
#[test]
fn tick_tails_publications_walk_the_plants_only_while_something_watches() {
    let (mut host, session, reader) = host(1.0);
    let mut kept = Vec::new();
    for _ in 0..4 {
        host.publish(true);
    }
    let (with, without) = publications(&reader, &mut kept);
    assert_eq!((with, without), (0, 5), "the install's publication and four more, none walking the plants");
    assert_eq!(session.shared.plant_walks.load(Ordering::SeqCst), 0);
    ingest(&session, std::mem::take(&mut kept));
    assert!(!session.shared.hub.lock().unwrap().watches.plants_fresh(), "the hub holds no sites to sample a watch with");

    // A watch registered now: the loop makes a publication with the sites at its command point.
    let (tx, rx) = mpsc::channel();
    assert!(host.handle(ToSim::Plants(tx)));
    let fresh = rx.try_recv().expect("answered at the command point").expect("a world runs");
    let names: std::collections::BTreeSet<&str> = fresh.plants.iter().map(|p| p.species).collect();
    for s in [Species::Springturf, Species::Lanternberry, Species::Bloomcrown] {
        assert!(names.contains(s.name()), "{s:?}'s stand among the sites: {names:?}");
    }
    assert_eq!(fresh.generation, host.generation);
    assert_eq!(publications(&reader, &mut kept), (1, 0), "the fetch is itself a publication, with its sites");
    let bounds = PatchBox { min: [0.0, 0.0, 0.0], max: [8.0, 3.0, 1.0] };
    {
        let mut h = session.shared.hub.lock().unwrap();
        h.watches.configure(WatchConfig::default()).unwrap();
        h.watches.register_with("store:food".into(), bounds, "food".into(), true, &fresh.snapshot, Some(&fresh.plants)).unwrap();
    }
    assert!(session.shared.plants_wanted.load(Ordering::SeqCst), "the loop sees the watch");
    host.publish(true);
    assert_eq!(publications(&reader, &mut kept), (1, 0), "a publication while watched walks the plants");
    session.shared.hub.lock().unwrap().watches.remove("store:food");
    host.publish(true);
    assert_eq!(publications(&reader, &mut kept), (0, 1), "and stops once nothing watches");
    assert_eq!(session.shared.plant_walks.load(Ordering::SeqCst), 2);
}

/// The book samples a new watch against the sites handed to it when its own are stale (a
/// publication without sites), and its flag follows its watches.
#[test]
fn tick_tails_a_watch_registered_without_fresh_sites_samples_the_fetched_ones() {
    use crate::watch_tests::{at, plant};
    let mut book = crate::watch::WatchBook::default();
    let wanted = book.wanted();
    let snap = at(0.0, Vec::new());
    book.publish_sites(&snap, None);
    assert!(!book.plants_fresh());
    let args = json!({"box": {"min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0]}, "label": "grove"});
    let report = book.patch_with(&args, &snap, &[plant(0.5, "lanternberry", 3.0)]).unwrap();
    assert_eq!(report["stock_now"]["lanternberry"]["organic"], json!(3.0), "{report}");
    assert!(wanted.load(Ordering::SeqCst), "a watch is held");
    book.clear();
    assert!(!wanted.load(Ordering::SeqCst), "none after a clear");
}

/// A save taken inside a run of ticks (the loop catching up at speed 8) is the world of exactly
/// one tick: loaded, it is the world a second run of the same start reaches in the same number
/// of ticks, bit for bit, water included. The save's copy is taken at the command point; the
/// encode and the write run on the writer thread while the loop goes on.
#[test]
fn tick_tails_a_save_taken_while_the_world_runs_holds_one_ticks_state() {
    let (mut host, _session, _reader) = host(8.0);
    let start = host.run.as_ref().unwrap().sim.world().tick();
    let dir = std::env::temp_dir().join(format!("cubarium-tick-tails-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (tx, rx) = mpsc::channel();
    let (reply, saved) = mpsc::channel();
    let target = dir.clone();
    host.after_tick = Some(Box::new(move |now| {
        if now == start + 3 {
            tx.send(ToSim::Save(target.clone(), Some(reply.clone()))).unwrap();
        }
    }));
    host.next = Instant::now() - PERIOD * 4;
    assert!(host.advance(&rx));
    host.writer.take().expect("the save reached its command point").join().unwrap();
    let meta = saved.try_recv().expect("the writer replied").expect("the save wrote");
    assert!(host.run.as_ref().unwrap().sim.world().tick() > meta.tick, "the run went on past the save");
    let loaded = prepare_loaded(&SimParams { threads: 1, ..Default::default() }, &dir).expect("the save loads");
    std::fs::remove_dir_all(&dir).unwrap();

    // The same start, stepped as the loop steps it, to the save's tick.
    let p = prepared();
    let mut sim = create::ready_sim(p.world, p.flora, p.fauna, p.exec.sim_config_with_reserve(SessionOptions::default().worker_reserve));
    create::set_water_every(&mut sim, p.exec.water_every);
    create::open_closed_outlet(&mut sim);
    while sim.world().tick() < meta.tick {
        sim.step();
    }
    assert_eq!(loaded.world.tick(), meta.tick);
    assert!(loaded.world.view().free.iter().any(|&v| v > 0.0), "fixture: the saved world holds free water");
    let same_cells = loaded.world.view().free.iter().zip(sim.world().view().free.iter()).all(|(a, b)| a.to_bits() == b.to_bits());
    assert!(same_cells, "the saved free water is the tick's");
    assert!(loaded.world.save() == sim.world().save(), "the saved world is the tick's, whole");
    assert_eq!(loaded.flora.view().stands.len(), sim.flora().view().stands.len());
}

/// **The evidence, by count:** the bytes the save's copy of the free water writes on the loop's
/// thread, before (every cell) and after (the blocks holding water).
#[test]
fn tick_tails_the_saves_water_copy_writes_only_the_wet_blocks() {
    let (host, _session, _reader) = host(1.0);
    let world = host.run.as_ref().unwrap().sim.world();
    let view = world.view();
    let cells: &[f64] = view.free;
    let before = std::mem::size_of_val(cells);
    let blocks = cubarium_voxel::water_journal::sparse_copy_blocks(cells);
    let after = blocks * cubarium_voxel::water_journal::COPY_BLOCK * 8;
    println!("tick-tails save copy: {} cells, {before} bytes written before, {after} after ({blocks} wet blocks)", cells.len());
    assert!(blocks >= 1, "fixture: water to copy");
    assert!(after < before);
    let copy = world.clone();
    assert!(copy.view().free.iter().zip(cells).all(|(a, b)| a.to_bits() == b.to_bits()));
}

/// **The evidence, by count:** over two simulated minutes of the default configuration, which
/// periodic pieces fall on each tick, before (every piece on a multiple of its period; the
/// route water read and the publication counted from the tick a world began, here 0 and 1)
/// and after (the phases of `cubarium_voxel::cadence`). Prints the largest number on one tick.
#[test]
fn tick_tails_the_periodic_pieces_no_longer_stack() {
    use cubarium_voxel::cadence::{self, on_phase};
    let fauna = cubarium_voxel_fauna::FaunaConfig::default();
    let world = cubarium_voxel::Config::default();
    let ticks = cubarium_voxel::ticks_at_least_one;
    let hz = cubarium_voxel::TICK_HZ;
    let min = cubarium_voxel::weather::TICKS_PER_MIN;
    // (name, period, step before, step after): a piece's step is the world's tick at the start
    // of the step that carries it. The world's own pieces read that tick; the animals' pieces
    // read the fauna's tick and the publication the tick after the step, both one higher, so
    // their step is their constant less one (`cadence.rs`'s table).
    let one_lower = |phase: u64| (phase + 19) % 20;
    let fields = cubarium_voxel_fauna::field_period_ticks(&fauna.cue);
    let field_phases = cadence::fauna_field_phases(fields);
    let pieces: Vec<(&str, u64, u64, u64)> = vec![
        // FIELD-PHASES: the four cue fields, all on one tick before, one each after; every
        // `fauna.cue.field_period_s` since SIM3X-SMELL (40 ticks), so their step is the phase
        // less one in that period.
        ("detritus field", fields, 0, (field_phases[0] + fields - 1) % fields),
        ("fungal field", fields, 0, (field_phases[1] + fields - 1) % fields),
        ("film field", fields, 0, (field_phases[2] + fields - 1) % fields),
        ("scent field", fields, 0, (field_phases[3] + fields - 1) % fields),
        ("slow water", u64::from(world.slow_water_every.max(1)), 0, cadence::SLOW_WATER),
        ("route water", ticks(fauna.teachers.route_water_every_s), 1, one_lower(cadence::ROUTE_WATER)),
        ("publication", ticks(cubarium_observatory::Cadence::default().sim_s), 0, one_lower(cadence::PUBLISH)),
        ("larva+colony", cubarium_voxel_fauna::colony::stride_ticks(&fauna), 0, one_lower(cadence::LARVA)),
        ("colonist flush", fauna.settlement.edit_period_ticks(hz), 0, cadence::COLONY_FLUSH),
        ("colonist scavenge", ticks(fauna.settlement.wood_meat.scavenge_period_s), 0, cadence::SCAVENGE),
        ("colonist wear", ticks(fauna.settlement.dig.wear_period_s), 0, cadence::WEAR),
        ("weather minute", min, 0, 0),
        ("vitals second", u64::from(hz), 0, 0),
        ("vitals minute", min, 0, 0),
    ];
    // PLANT-EVERY-TICK: the plant slices are on every tick (40 on the 40-tick clock), so they
    // are on no piece's tick more than another's and are not counted here.
    let most = |after: bool| {
        let mut worst = (0usize, 0u64, Vec::new());
        for t in 0..2 * min {
            let due: Vec<&str> = pieces
                .iter()
                .filter(|(_, every, before_p, after_p)| on_phase(t, *every, if after { *after_p } else { *before_p }))
                .map(|p| p.0)
                .collect();
            if due.len() > worst.0 {
                worst = (due.len(), t, due);
            }
        }
        worst
    };
    let (b, a) = (most(false), most(true));
    println!("tick-tails schedule before: {} pieces at tick {}: {:?}", b.0, b.1, b.2);
    println!("tick-tails schedule after:  {} pieces at tick {}: {:?}", a.0, a.1, a.2);
    // After, only the pieces left on residue 0 (the larva clock, the weather's and the vitals'
    // minute and second) can share a tick; every moved piece is alone on its ticks.
    for t in 0..2 * min {
        let moved: Vec<&str> = pieces
            .iter()
            .filter(|(_, every, _, p)| *p % 20 != 0 && on_phase(t, *every, *p))
            .map(|p| p.0)
            .collect();
        let others = pieces.iter().filter(|(_, every, _, p)| on_phase(t, *every, *p)).count();
        assert!(moved.is_empty() || others == 1, "tick {t}: {moved:?} shares its tick");
    }
    assert!(a.0 < b.0, "fewer pieces stack after ({}) than before ({})", a.0, b.0);
}

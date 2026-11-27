//! REV-TABS 19: a closed world's count history is not readable: closing resets the series as
//! installing does, and `query("counts")` holds nothing until the next world publishes.
//! REV-LEFTOVERS: nor are its 6 h history, its life records or its undelivered life events.

use super::*;

fn deliver(session: &Session, messages: Vec<ToReader>) {
    let (tx, rx) = mpsc::channel();
    for message in messages {
        tx.send(message).unwrap();
    }
    drop(tx);
    ingest_main(rx, &session.shared, 8);
}

#[test]
fn closing_a_world_drops_its_count_history() {
    let session = Session::new(SessionOptions { feed: false, ..Default::default() });
    let world = World::empty(cubarium_voxel::Config { width: 8, height: 4, depth: 2, ..Default::default() });
    let flora = Flora::new(Default::default());
    let fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
    let mut observer = Observer::new("counts close test", Cadence::default());
    let controls = Controls { speed: 1.0, paused: true, min_speed: MIN_SPEED, max_speed: MAX_SPEED };
    let snap = observer.publish(&world, &flora, &fauna, controls, Instant::now()).snapshot;
    deliver(&session, vec![ToReader::Publication(Box::new(snap), Vec::new())]);
    let open = session.query("counts", &Value::Null).unwrap();
    assert_eq!(open["samples"].as_array().map(Vec::len), Some(1), "the open world's sample: {open}");
    assert!(open["today"]["day"].as_i64().unwrap() >= 1);

    deliver(&session, vec![ToReader::Closed]);
    let closed = session.query("counts", &Value::Null).unwrap();
    assert_eq!(closed["samples"], json!([]), "no sample of the closed world");
    assert_eq!(closed["species"], json!([]), "no species of the closed world");
    assert_eq!(closed["newest_s"], Value::Null);
    assert_eq!(closed["today"]["day"], 0, "no day of the closed world");
}

#[test]
fn closing_a_world_drops_its_history_life_records_and_events() {
    use cubarium_observatory::{LifeEvent, What};
    let session = Session::new(SessionOptions { feed: false, ..Default::default() });
    let world = World::empty(cubarium_voxel::Config { width: 8, height: 4, depth: 2, ..Default::default() });
    let flora = Flora::new(Default::default());
    let fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
    let mut observer = Observer::new("history close test", Cadence::default());
    let controls = Controls { speed: 1.0, paused: true, min_speed: MIN_SPEED, max_speed: MAX_SPEED };
    let snap = observer.publish(&world, &flora, &fauna, controls, Instant::now()).snapshot;
    let born = |animal: u64| LifeEvent { tick: 1, animal, what: What::Born { species: "bellwing".into(), how: "introduced".into(), parent: None } };
    deliver(&session, vec![
        ToReader::Publication(Box::new(snap.clone()), Vec::new()),
        ToReader::Feed { chunks: Vec::new(), frame: None, events: vec![born(41)] },
    ]);
    let samples = |s: &Session| s.query("history", &Value::Null).unwrap()["samples"].as_array().map_or(0, Vec::len);
    assert_eq!(samples(&session), 1, "the open world's history sample");
    assert!(session.query("animal", &json!({"id": 41})).is_ok(), "the open world's life record");

    // A second event waits undelivered when the world closes.
    deliver(&session, vec![ToReader::Feed { chunks: Vec::new(), frame: None, events: vec![born(42)] }, ToReader::Closed]);
    assert_eq!(samples(&session), 0, "no history sample of the closed world");
    for id in [41, 42] {
        assert!(session.query("animal", &json!({"id": id})).is_err(), "no life record of animal {id} of the closed world");
    }
    assert!(session.take_events().is_empty(), "no life event of the closed world is handed out");

    // The next world's publications are read as before.
    deliver(&session, vec![
        ToReader::Publication(Box::new(snap), Vec::new()),
        ToReader::Feed { chunks: Vec::new(), frame: None, events: vec![born(43)] },
    ]);
    assert_eq!(samples(&session), 1, "the next world's history starts with its own sample");
    assert!(session.query("animal", &json!({"id": 43})).is_ok(), "the next world's life record");
}

/// REV-LEFTOVERS-TESTS (independent): a world installed after a close (its `Reset`, as
/// `install` sends it) starts clean and reads normally — none of the closed world's life
/// records or queued events come back with it, its history and counts hold only its own
/// sample, and its own events are handed out. Between the close and the install nothing of the
/// first world answers.
#[test]
fn a_world_installed_after_a_close_never_reads_the_closed_worlds_records() {
    use cubarium_observatory::{LifeEvent, What};
    let session = Session::new(SessionOptions { feed: false, ..Default::default() });
    let world = World::empty(cubarium_voxel::Config { width: 8, height: 4, depth: 2, ..Default::default() });
    let flora = Flora::new(Default::default());
    let fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
    let mut observer = Observer::new("close then install test", Cadence::default());
    let controls = Controls { speed: 1.0, paused: true, min_speed: MIN_SPEED, max_speed: MAX_SPEED };
    let snap = observer.publish(&world, &flora, &fauna, controls, Instant::now()).snapshot;
    let reset = |generation: u64, label: &str| ToReader::Reset {
        generation,
        label: label.into(),
        dims: [8, 4, 2],
        chunk_dims: [0; 3],
        voxel_m: 1.0,
        history: HistoryConfig::default(),
        vitals: VitalsConfig::default(),
        chunks: Vec::new(),
        frame: None,
    };
    let born = |animal: u64| LifeEvent { tick: 1, animal, what: What::Born { species: "bellwing".into(), how: "introduced".into(), parent: None } };
    let samples = |s: &Session, q: &str| s.query(q, &Value::Null).unwrap()["samples"].as_array().map_or(0, Vec::len);
    let remembered = |s: &Session, id: u64| s.query("animal", &json!({"id": id})).is_ok();

    // World one: a sample, two life records, one of them still queued at the close.
    deliver(&session, vec![
        reset(1, "world one"),
        ToReader::Publication(Box::new(snap.clone()), Vec::new()),
        ToReader::Feed { chunks: Vec::new(), frame: None, events: vec![born(41)] },
    ]);
    assert_eq!(session.take_events().len(), 1, "fixture: world one's first event is handed out");
    deliver(&session, vec![
        ToReader::Feed { chunks: Vec::new(), frame: None, events: vec![born(42)] },
        ToReader::Closed,
    ]);
    assert_eq!((samples(&session, "history"), samples(&session, "counts")), (0, 0), "closed: no series");
    assert!(!remembered(&session, 41) && !remembered(&session, 42), "closed: no life record");
    assert!(session.query("summary", &Value::Null).is_err(), "closed: no snapshot");

    // World two is installed and publishes.
    deliver(&session, vec![
        reset(2, "world two"),
        ToReader::Publication(Box::new(snap), Vec::new()),
        ToReader::Feed { chunks: Vec::new(), frame: None, events: vec![born(43)] },
    ]);
    assert!(!remembered(&session, 41) && !remembered(&session, 42), "world one's records never come back");
    assert!(remembered(&session, 43), "world two's own record reads");
    let events: Vec<u64> = session.take_events().iter().map(|e| e.animal).collect();
    assert_eq!(events, vec![43], "only world two's events are handed out");
    assert_eq!(samples(&session, "history"), 1, "world two's history is its own sample");
    assert_eq!(samples(&session, "counts"), 1, "world two's counts are its own sample");
    assert!(session.query("summary", &Value::Null).is_ok(), "world two's snapshot reads");
}

//! REV-TABS 19: a closed world's count history is not readable: closing resets the series as
//! installing does, and `query("counts")` holds nothing until the next world publishes.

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

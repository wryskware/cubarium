//! NOTICES-TESTS, session level: a replaced world leaves no watch history behind.
use super::*;
use crate::watch_tests::{HOUR, MIN, animal, at, config};

fn colony_notices(reset_between: bool) -> Vec<Notice> {
    let session = Session::new(SessionOptions {
        feed: false,
        ..Default::default()
    });
    session.set_watch_config(config()).unwrap();
    let (tx, rx) = mpsc::channel();
    let here = || vec![animal(1, "Loftstrider", [0.5, 0.5, 0.5])];
    tx.send(ToReader::Publication(Box::new(at(0.0, here())), Some(Vec::new())))
        .unwrap();
    drop(tx);
    ingest_main(rx, &session.shared, 8);
    let args =
        json!({"box": {"min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0]}, "label": "east grove"});
    session.query("patch", &args).unwrap();

    // World A: the loftstrider lives in the grove for three hours.
    let (tx, rx) = mpsc::channel();
    let mut t = MIN;
    while t <= 3.0 * HOUR {
        tx.send(ToReader::Publication(Box::new(at(t, here())), Some(Vec::new())))
            .unwrap();
        t += MIN;
    }
    if reset_between {
        tx.send(ToReader::Reset {
            generation: 2,
            label: "world B".into(),
            dims: [8, 4, 2],
            chunk_dims: [0; 3],
            voxel_m: 1.0,
            history: HistoryConfig::default(),
            vitals: VitalsConfig::default(),
            chunks: Vec::new(),
            frame: None,
        })
        .unwrap();
    }
    // World B (a loaded save whose clock happens to continue): no loftstrider, ever.
    while t <= 6.0 * HOUR {
        tx.send(ToReader::Publication(
            Box::new(at(t, Vec::new())),
            Some(Vec::new()),
        ))
        .unwrap();
        t += MIN;
    }
    drop(tx);
    ingest_main(rx, &session.shared, 8);
    session
        .take_notices()
        .into_iter()
        .filter(|n| n.kind == "colony")
        .collect()
}

#[test]
fn a_replaced_world_raises_no_notice_about_the_previous_world() {
    let control = colony_notices(false);
    assert_eq!(
        control.len(),
        1,
        "the fixture's absence fires without a reset: {control:?}"
    );
    let after_reset = colony_notices(true);
    assert!(
        after_reset.is_empty(),
        "stale notice about world A: {after_reset:?}"
    );
}

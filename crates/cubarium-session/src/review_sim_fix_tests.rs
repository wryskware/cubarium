//! REVIEW-SIM-FIX, session level: a watch registered from a plant fetch is sampled by the
//! publication the loop made between answering the fetch and the registration.
use super::*;
use crate::watch::WatchConfig;
use cubarium_voxel::{Command as WorldCommand, Material};

fn host() -> (Loop, Session, Receiver<ToReader>) {
    let options = SessionOptions { feed: false, ..SessionOptions::default() };
    let session = Session::new(options.clone());
    let (out, reader) = mpsc::channel();
    let mut host = Loop::new(options, out, session.shared.clone());
    let mut world = World::empty(cubarium_voxel::Config { width: 8, height: 6, depth: 2, voxel_m: 0.25, rain_m_per_s: 0.0, ..Default::default() });
    for x in 0..8 {
        for z in 0..2 {
            world.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let prepared = Prepared {
        world,
        flora: Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(0.25)),
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "review sim fix".into(),
        exec: SimParams { threads: 1, ..Default::default() },
    };
    host.install(prepared, 0);
    (host, session, reader)
}

/// Hand the loop's messages so far to the hub, as its ingest thread would; the publications
/// among them, by whether they carried plant sites.
fn ingest(session: &Session, reader: &Receiver<ToReader>) -> (usize, usize) {
    let (tx, rx) = mpsc::channel();
    let (mut with, mut without) = (0, 0);
    while let Ok(m) = reader.try_recv() {
        if let ToReader::Publication(_, plants) = &m {
            if plants.is_some() {
                with += 1;
            } else {
                without += 1;
            }
        }
        tx.send(m).unwrap();
    }
    drop(tx);
    ingest_main(rx, &session.shared, 64);
    (with, without)
}

/// No watch, so the hub holds no fresh sites; a patch query fetches them from the loop. The
/// loop's periodic publication lands between its answer and the registration (a tick later,
/// a new sample period): it must carry the sites, so the hub stays fresh and the new watch is
/// sampled by it (its first row from the fetch, its second from that publication).
#[test]
fn a_publication_between_the_plant_fetch_and_its_watch_carries_the_sites() {
    let (mut host, session, reader) = host();
    session.shared.hub.lock().unwrap().watches.configure(WatchConfig { sample_period_s: 1e-3, ..WatchConfig::default() }).unwrap();
    host.publish(true);
    let (with, _) = ingest(&session, &reader);
    assert_eq!(with, 0, "no publication walks the plants while nothing watches");
    assert!(!session.shared.hub.lock().unwrap().watches.plants_fresh());

    // What `query("patch")` does when the hub's sites are stale, the loop's side by hand.
    let fetch = session.shared.fetching_plants();
    let (tx, rx) = mpsc::channel();
    assert!(host.handle(ToSim::Plants(tx)));
    let fresh = rx.try_recv().expect("answered at the command point").expect("a world runs");
    // The window: the loop steps and publishes before the caller takes the hub.
    host.run.as_mut().unwrap().sim.step();
    host.publish(true);
    let args = json!({"box": {"min": [0.0, 0.0, 0.0], "max": [2.0, 1.0, 0.5]}, "label": "grove"});
    session.shared.hub.lock().unwrap().watches.patch_with(&args, &fresh.snapshot, &fresh.plants).unwrap();
    drop(fetch);
    assert_eq!(session.shared.plants_fetching.load(Ordering::SeqCst), 0, "the fetch is no longer counted");

    let (with, without) = ingest(&session, &reader);
    assert_eq!((with, without), (2, 0), "the fetch's publication and the one in the window both carry sites");
    let h = session.shared.hub.lock().unwrap();
    assert!(h.watches.plants_fresh(), "the hub's sites are the latest publication's");
    let snap = h.snapshot.clone().expect("published");
    drop(h);
    let report = session.shared.hub.lock().unwrap().watches.patch(&args, &snap).unwrap();
    assert_eq!(report["samples"], json!(2), "the registration's row and the window publication's: {report}");
}

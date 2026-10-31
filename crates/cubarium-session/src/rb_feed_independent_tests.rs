//! Independent RB-FEED checks. Only the fixture drives private loop/ingest entry points;
//! expectations come from a standalone Tracker or a fresh build of the actual layers.
//! Channels schedule the threaded case; no clock polling or sleeps are needed.

use super::super::*;
use cubarium_voxel::{CellEdit, Config, Material};
use std::collections::BTreeMap;

const FEED: FeedConfig = FeedConfig { pore_sweep: 1 };
const DEADLINE: Duration = Duration::from_secs(2);

fn specimen(width: u32, material: Material) -> Prepared {
    let mut world = World::empty(Config {
        width,
        height: 8,
        depth: 2,
        voxel_m: 0.25,
        ..Default::default()
    });
    world.apply_batch(&[CellEdit {
        x: 1,
        y: 1,
        z: 0,
        material,
    }]);
    Prepared {
        world,
        flora: Flora::new(Default::default()),
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: format!("feed specimen {width}"),
        exec: SimParams {
            threads: 1,
            water_every: 1,
            ..Default::default()
        },
    }
}

struct Rig {
    reader: Arc<Session>,
    host: Loop,
    messages: Receiver<ToReader>,
}

impl Rig {
    fn new(feed: bool) -> Self {
        let options = SessionOptions {
            feed,
            feed_config: FEED,
            exec: SimParams {
                threads: 1,
                water_every: 1,
                ..Default::default()
            },
            speed: 1.0,
            max_events: 16,
            ..Default::default()
        };
        // Its own loop stays empty: the driven loop below owns the only running world.
        let reader = Arc::new(Session::new(options.clone()));
        let (out, messages) = mpsc::channel();
        let host = Loop::new(options, out, reader.shared.clone());
        Self {
            reader,
            host,
            messages,
        }
    }

    fn install(&mut self, width: u32, material: Material) {
        self.host.install(specimen(width, material), 0);
        self.host.store_status();
    }

    fn step(&mut self, x: i64, material: Material) {
        let run = self.host.run.as_mut().unwrap();
        run.sim.with_layers_mut(|world, _, _| {
            world.apply_batch(&[CellEdit {
                x,
                y: 2,
                z: 0,
                material,
            }]);
        });
        run.sim.step();
        run.moved = true;
        self.host.feed();
        self.host.store_status();
    }

    fn ingest(&self, messages: impl IntoIterator<Item = ToReader>) {
        let (tx, rx) = mpsc::channel();
        for message in messages {
            tx.send(message).unwrap();
        }
        drop(tx);
        // A disconnected, finite queue: recv cannot wait for a future publication.
        ingest_main(rx, &self.reader.shared, 16);
    }

    fn drain(&self) {
        self.ingest(self.messages.try_iter());
    }

    fn take(&self) -> View {
        self.drain();
        self.reader.take_view()
    }

    fn whole(&self) -> View {
        let (world, flora, fauna) = self.host.run.as_ref().unwrap().sim.layers();
        View::whole(world, flora, fauna, self.host.generation)
    }
}

fn chunks(chunks: &[ChunkData]) -> BTreeMap<[u32; 3], ChunkData> {
    chunks
        .iter()
        .map(|chunk| (chunk.at, chunk.clone()))
        .collect()
}

fn matches_whole(actual: &View, expected: &View) {
    assert!(actual.full, "the first delivered view must be full");
    assert_eq!(actual.generation, expected.generation);
    assert_eq!(actual.dims, expected.dims);
    assert_eq!(actual.chunk_dims, expected.chunk_dims);
    assert_eq!(actual.voxel_m, expected.voxel_m);
    let count: u32 = actual.chunk_dims.into_iter().product();
    assert_eq!(
        actual.chunks.len(),
        count as usize,
        "every chunk exactly once"
    );
    assert_eq!(
        chunks(&actual.chunks),
        chunks(&expected.chunks),
        "fresh world contents"
    );
    assert_eq!(
        actual.frame.as_deref(),
        expected.frame.as_deref(),
        "current frame"
    );
}

#[test]
fn no_subscriber_preserves_events_notices_and_publications() {
    let mut rig = Rig::new(false);
    rig.install(32, Material::Rock);
    assert!(!rig.reader.view_subscribed());
    for x in [1, 17, 2] {
        rig.step(x, Material::Soil);
    }
    let tick = rig.whole().frame.unwrap().tick;
    rig.host.run.as_mut().unwrap().events.push(LifeEvent {
        tick,
        animal: 41,
        what: cubarium_observatory::What::Matured,
    });
    rig.host.feed();
    rig.host
        .notice(Notice::say("console", "feed-independent notice"));
    rig.host.publish(true);
    rig.host.store_status();
    let view = rig.take();
    assert_eq!(
        rig.reader.status().feed_updates,
        0,
        "zero feed builds while unsubscribed"
    );
    assert!(
        view.chunks.is_empty() && view.frame.is_none(),
        "no unsubscribed view payload"
    );
    assert_eq!(view.dims, [32, 8, 2]);
    let events = rig.reader.take_events();
    assert!(events.iter().any(|e| e.tick == tick
        && e.animal == 41
        && e.what == cubarium_observatory::What::Matured));
    assert!(
        rig.reader
            .take_notices()
            .iter()
            .any(|n| n.text == "feed-independent notice")
    );
    let clock = rig
        .reader
        .query("clock", &json!({}))
        .expect("snapshots flow without a view subscriber");
    assert_eq!(clock["tick"], tick);
    assert!(rig.reader.query("guide", &json!({})).is_ok());
}

#[test]
fn feed_true_matches_an_independent_legacy_tracker_each_tick() {
    let mut rig = Rig::new(true);
    rig.install(32, Material::Rock);
    assert!(
        rig.reader.view_subscribed(),
        "feed:true owns the initial subscription"
    );
    let (world, flora, _) = rig.host.run.as_ref().unwrap().sim.layers();
    let mut legacy = Tracker::new(world, FEED);
    legacy.update_surfaces(world, flora);
    let first = rig.take();
    matches_whole(&first, &rig.whole());
    assert_eq!(chunks(&first.chunks), chunks(&legacy.take_dirty()));
    for (x, material) in [
        (1, Material::Soil),
        (17, Material::Rock),
        (1, Material::Air),
    ] {
        rig.step(x, material);
        let (world, flora, fauna) = rig.host.run.as_ref().unwrap().sim.layers();
        // The pre-subscription algorithm, independent of follow_subscription/Loop::feed.
        legacy.update(world);
        legacy.update_surfaces(world, flora);
        let expected = legacy.take_dirty();
        assert!(
            !expected.is_empty(),
            "fixture changes an encoded chunk each tick"
        );
        let actual = rig.take();
        assert!(!actual.full);
        assert_eq!(
            chunks(&actual.chunks),
            chunks(&expected),
            "legacy dirty chunks at tick {}",
            world.tick()
        );
        assert_eq!(
            actual.frame.as_deref(),
            Some(&Frame::of(world, flora, fauna))
        );
    }
}

#[test]
fn late_subscriber_gets_current_full_then_reconstructible_deltas() {
    let mut rig = Rig::new(false);
    rig.install(48, Material::Rock);
    let _ = rig.take();
    rig.step(17, Material::Soil);
    rig.step(33, Material::Rock);
    let _ = rig.take();
    rig.reader.subscribe_view();
    rig.step(1, Material::Soil);
    let first = rig.take();
    matches_whole(&first, &rig.whole());
    let mut reconstructed = chunks(&first.chunks);
    for (x, material) in [
        (17, Material::Rock),
        (33, Material::Air),
        (1, Material::Air),
    ] {
        rig.step(x, material);
        let delta = rig.take();
        assert!(!delta.full, "subsequent views must be deltas");
        assert!(!delta.chunks.is_empty(), "fixture exercises delta payloads");
        assert!(
            delta.chunks.len() < reconstructed.len(),
            "a local edit is not another full view"
        );
        assert_eq!(delta.generation, first.generation);
        reconstructed.extend(chunks(&delta.chunks));
        let expected = rig.whole();
        assert_eq!(
            reconstructed,
            chunks(&expected.chunks),
            "apply ordered deltas to the full view"
        );
        assert_eq!(delta.frame.as_deref(), expected.frame.as_deref());
    }
}

#[test]
fn counted_subscribers_stop_at_zero_and_restart_full() {
    let mut rig = Rig::new(false);
    rig.install(32, Material::Rock);
    let _ = rig.take();
    rig.reader.unsubscribe_view();
    assert!(
        !rig.reader.view_subscribed(),
        "unsubscribing at zero cannot underflow"
    );
    rig.reader.subscribe_view();
    rig.reader.subscribe_view();
    rig.step(1, Material::Soil);
    matches_whole(&rig.take(), &rig.whole());
    rig.reader.unsubscribe_view();
    assert!(
        rig.reader.view_subscribed(),
        "one of two subscribers remains"
    );
    let before = rig.reader.status().feed_updates;
    rig.step(17, Material::Rock);
    let remaining = rig.take();
    assert!(remaining.frame.is_some() && !remaining.chunks.is_empty());
    assert!(
        rig.reader.status().feed_updates > before,
        "remaining subscriber still gets work"
    );
    rig.reader.unsubscribe_view();
    assert!(
        !rig.reader.view_subscribed(),
        "the last unsubscribe decrements to zero"
    );
    let before = rig.reader.status().feed_updates;
    rig.step(1, Material::Air);
    let stopped = rig.take();
    assert_eq!(
        rig.reader.status().feed_updates,
        before,
        "last unsubscribe stops feed work"
    );
    assert!(stopped.chunks.is_empty());
    // A take retains the newest frame: drain semantics are checked separately from work.
    rig.reader.unsubscribe_view();
    assert!(!rig.reader.view_subscribed());
    rig.reader.subscribe_view();
    rig.step(17, Material::Air);
    matches_whole(&rig.take(), &rig.whole());
}

#[test]
fn fresh_full_views_replace_stale_chunks_and_reject_old_generations() {
    let mut rig = Rig::new(true);
    rig.install(48, Material::Rock);
    let _ = rig.take();
    rig.step(33, Material::Soil);
    rig.drain(); // Leave a real pending delta in the hub before subscribing again.
    let mut stale = rig.whole().chunks[0].clone();
    stale.at = [99, 0, 0]; // A prior buffer's entry outside this world's chunk grid.
    rig.ingest([ToReader::Feed {
        chunks: vec![stale],
        frame: None,
        events: vec![],
    }]);
    rig.reader.subscribe_view();
    rig.step(1, Material::Soil);
    matches_whole(&rig.take(), &rig.whole());

    // Queue a full old-generation subscription, then install a smaller, distinct world.
    // Deliberately deliver the old full after Reset to exercise the generation check.
    rig.reader.subscribe_view();
    rig.host.feed();
    let old_full: Vec<_> = rig.messages.try_iter().collect();
    assert!(
        old_full
            .iter()
            .any(|m| matches!(m, ToReader::Subscribed { .. }))
    );
    rig.install(16, Material::Soil);
    rig.drain();
    rig.ingest(old_full);
    let switched = rig.take();
    assert_eq!(switched.generation, 2);
    matches_whole(&switched, &rig.whole());
}

#[test]
fn subscriptions_on_another_thread_during_periods_do_not_mix_worlds() {
    let mut rig = Rig::new(false);
    rig.install(32, Material::Rock);
    let _ = rig.take();
    let reader = rig.reader.clone();
    let (at_tick, tick_rx) = mpsc::channel();
    let (resume, resume_rx) = mpsc::channel();
    rig.host.after_tick = Some(Box::new(move |tick| {
        at_tick.send(tick).unwrap();
        resume_rx
            .recv_timeout(DEADLINE)
            .expect("subscriber releases the loop");
    }));
    let (finished, completed) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let (_commands, commands_rx) = mpsc::channel();
        for round in 0..4 {
            if round == 2 {
                rig.install(16, Material::Soil);
            }
            // One genuine loop period/tick, paused so wall-clock pacing cannot add ticks.
            let run = rig.host.run.as_mut().unwrap();
            run.console.paused = true;
            run.console.pending_steps = 1;
            assert!(rig.host.period(&commands_rx));
            let actual = rig.take();
            matches_whole(&actual, &rig.whole());
            assert_eq!(actual.generation, if round < 2 { 1 } else { 2 });
        }
        finished.send(()).unwrap();
    });
    for _ in 0..4 {
        tick_rx
            .recv_timeout(DEADLINE)
            .expect("loop reaches a tick without deadlocking");
        reader.unsubscribe_view(); // Drop the subscription held through the last period.
        reader.subscribe_view();
        reader.subscribe_view();
        reader.unsubscribe_view();
        assert!(reader.view_subscribed());
        reader.unsubscribe_view();
        reader.unsubscribe_view();
        assert!(!reader.view_subscribed());
        reader.subscribe_view();
        resume.send(()).unwrap();
    }
    completed
        .recv_timeout(DEADLINE)
        .expect("loop completes without deadlocking");
    worker.join().expect("loop never panics");
}

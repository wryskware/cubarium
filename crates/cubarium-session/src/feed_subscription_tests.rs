//! RB-FEED: the view feed is an explicit subscription. A session without one builds no
//! feed while it ticks; a subscriber taken from the install on gets the view the old
//! default (`feed: true`) built; a subscription that begins on a running world makes the
//! next take whole. The loop is driven by hand (a tick, then the feed, as a clock period
//! runs them) so the two sessions compared see the same world at the same ticks.

use super::*;

#[path = "rb_feed_independent_tests.rs"]
mod independent;

const TINY: &str = "threads = 1\n\
     [world]\nwidth = 32\nheight = 24\ndepth = 4\nvoxel_m = 0.25\n\
     [world.landform]\npreset = \"default\"\n\
     [world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n\
     [world.climate]\nopening_min_s = 1.0\n\
     [world.founding]\nwater_preroll = \"simulate\"\n";

/// A tiny founded world, single-threaded so two copies step alike.
fn prepared() -> Prepared {
    let dir = std::env::temp_dir().join(format!("cubarium-feed-sub-{}-{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tiny.toml");
    std::fs::write(&path, TINY).unwrap();
    let spec = WorldSpec { config: Some(path), seed: Some(5), ..WorldSpec::default() };
    let p = prepare_new(&spec.sim_params().unwrap(), &spec).expect("a tiny world founds");
    let _ = std::fs::remove_dir_all(&dir);
    p
}

/// Both sessions compared take a clone: a cloned `Fauna` steps differently from the
/// original it was cloned from (seen here: animal positions part after a few ticks), so
/// the original is never one of the two.
fn copy(p: &Prepared) -> Prepared {
    Prepared { world: p.world.clone(), flora: p.flora.clone(), fauna: p.fauna.clone(), label: p.label.clone(), exec: p.exec.clone() }
}

/// A loop driven by hand over a session's shared state (the session's own loop holds no
/// world, so it never touches the feed).
struct Host {
    session: Session,
    host: Loop,
    rx: Receiver<ToReader>,
}

fn host(feed: bool) -> Host {
    let options = || SessionOptions { feed, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() };
    let session = Session::new(options());
    let (out, rx) = mpsc::channel();
    let host = Loop::new(options(), out, session.shared.clone());
    Host { session, host, rx }
}

impl Host {
    /// One tick, then the feed.
    fn tick(&mut self) {
        let r = self.host.run.as_mut().unwrap();
        r.sim.step();
        r.moved = true;
        self.host.feed();
    }

    /// What the loop sent so far, through the ingest into the hub.
    fn ingest(&mut self) {
        let (tx, rx) = mpsc::channel();
        for m in self.rx.try_iter() {
            tx.send(m).unwrap();
        }
        drop(tx);
        ingest_main(rx, &self.session.shared, 4096);
    }

    /// What the loop sent so far, through the ingest into the hub, then a reader's take.
    fn take(&mut self) -> View {
        self.ingest();
        self.session.take_view()
    }

    fn run(&self) -> &Run {
        self.host.run.as_ref().unwrap()
    }

    /// A whole view built straight from the world in hand, as the install path builds one.
    fn whole_now(&self) -> (Vec<ChunkData>, Frame) {
        let (world, flora, fauna) = self.run().sim.layers();
        let mut t = Tracker::new(world, FeedConfig::default());
        t.update_surfaces(world, flora);
        let mut chunks = t.take_dirty();
        let cd = t.dims().1;
        chunks.sort_unstable_by_key(|c| c.at[0] + cd[0] * (c.at[1] + cd[1] * c.at[2]));
        (chunks, Frame::of(world, flora, fauna))
    }
}

fn assert_same(what: &str, a: &View, b: &View) {
    assert_eq!(a.generation, b.generation, "{what}: generation");
    assert_eq!(a.dims, b.dims, "{what}: dims");
    assert_eq!(a.chunk_dims, b.chunk_dims, "{what}: chunk grid");
    assert_eq!(a.voxel_m, b.voxel_m, "{what}: voxel size");
    assert_eq!(a.full, b.full, "{what}: full");
    assert_eq!(a.chunks.len(), b.chunks.len(), "{what}: chunk count");
    assert!(a.chunks == b.chunks, "{what}: chunk contents differ");
    assert_eq!(a.frame.as_deref(), b.frame.as_deref(), "{what}: frame");
}

#[test]
fn without_a_subscriber_the_loop_builds_no_feed_and_events_still_flow() {
    let mut h = host(false);
    h.host.install_mode(prepared(), 0, None, false);
    assert!(h.run().tracker.is_none(), "no tracker without a subscriber");
    for _ in 0..4 {
        h.tick();
    }
    assert_eq!(h.run().feed_updates, 0, "no feed update was built");
    let v = h.take();
    assert_eq!(v.generation, 1);
    assert_eq!(v.dims, [32, 24, 4], "the world's shape still reaches a reader");
    assert!(v.chunks.is_empty() && v.frame.is_none(), "no chunks or frame without a subscriber");
    // Life events travel with the feed message whatever the subscription: one queued on
    // the run reaches the hub's book and event list.
    let r = h.host.run.as_mut().unwrap();
    r.events.push(LifeEvent { tick: r.sim.world().tick(), animal: 7, what: cubarium_observatory::What::Matured });
    h.host.feed();
    let _ = h.take();
    assert!(
        h.session.take_events().iter().any(|e| e.animal == 7 && e.what == cubarium_observatory::What::Matured),
        "the event reached the reader"
    );
}

#[test]
fn a_subscriber_gets_the_view_the_old_default_built() {
    let p = prepared();
    let mut old = host(true);
    let mut new = host(false);
    new.session.subscribe_view();
    old.host.install_mode(copy(&p), 0, None, false);
    new.host.install_mode(copy(&p), 0, None, false);
    let (a, b) = (old.take(), new.take());
    assert!(a.full && !a.chunks.is_empty() && a.frame.is_some(), "the old default's first view is whole");
    assert_same("the install view", &a, &b);
    for i in 0..6 {
        old.tick();
        new.tick();
        // Take every other tick too, so unioned updates are compared as well.
        if i % 2 == 1 {
            assert_eq!(old.run().sim.world().tick(), new.run().sim.world().tick());
            assert_same(&format!("after tick {i}"), &old.take(), &new.take());
        }
    }
    assert_eq!(old.run().feed_updates, new.run().feed_updates, "the same feed work");
}

#[test]
fn a_late_subscription_starts_with_a_whole_view_and_unsubscribing_stops_the_feed() {
    let mut h = host(false);
    h.host.install_mode(prepared(), 0, None, false);
    for _ in 0..3 {
        h.tick();
    }
    let _ = h.take();
    assert_eq!(h.run().feed_updates, 0);

    h.session.subscribe_view();
    assert!(h.session.view_subscribed());
    h.tick();
    let v = h.take();
    let [cx, cy, cz] = v.chunk_dims;
    assert!(v.full, "the first take after subscribing is full");
    assert_eq!(v.generation, 1);
    assert_eq!(v.chunks.len() as u32, cx * cy * cz, "every chunk is in the first take");
    let tick = h.run().sim.world().tick();
    assert_eq!(v.frame.as_ref().map(|f| f.tick), Some(tick), "the frame is the world now");
    let (chunks, frame) = h.whole_now();
    assert!(v.chunks == chunks, "the chunks are the world as it stands");
    assert_eq!(v.frame.as_deref(), Some(&frame));
    assert!(h.run().feed_updates >= 1, "the subscription's view counts as feed work");

    h.tick();
    let next = h.take();
    assert!(!next.full, "after the whole view, takes are deltas");
    assert_eq!(next.frame.as_ref().map(|f| f.tick), Some(tick + 1));

    // A second subscription while one is held: its first take is whole again.
    h.session.subscribe_view();
    h.tick();
    let again = h.take();
    assert!(again.full && again.chunks.len() as u32 == cx * cy * cz, "a new subscriber starts whole");

    h.session.unsubscribe_view();
    assert!(h.session.view_subscribed(), "one subscription is still held");
    h.session.unsubscribe_view();
    h.session.unsubscribe_view(); // one too many: nothing changes
    assert!(!h.session.view_subscribed());
    let before = h.run().feed_updates;
    for _ in 0..3 {
        h.tick();
    }
    assert!(h.run().tracker.is_none(), "the last unsubscribe drops the tracker");
    assert_eq!(h.run().feed_updates, before, "no feed work after the last unsubscribe");
}

#[test]
fn takes_between_a_subscribe_and_its_whole_view_hand_out_nothing() {
    // One subscription from the options; the reader has taken the install view.
    let mut h = host(true);
    h.host.install_mode(prepared(), 0, None, false);
    assert!(h.take().full);
    // A delta built before the new subscription, still in flight when it begins.
    h.tick();
    h.session.subscribe_view();
    let early = h.session.take_view();
    assert!(!early.full && early.chunks.is_empty() && early.frame.is_none(), "nothing before the loop answers");
    h.ingest();
    let late = h.session.take_view();
    assert!(!late.full && late.chunks.is_empty() && late.frame.is_none(), "an older delta landing late is held back");
    // The loop's next period answers with the whole view; that is the first take with content.
    h.tick();
    let v = h.take();
    let [cx, cy, cz] = v.chunk_dims;
    assert!(v.full, "the first take with content is full");
    assert_eq!(v.chunks.len() as u32, cx * cy * cz, "every chunk");
    let (chunks, frame) = h.whole_now();
    assert!(v.chunks == chunks, "the chunks are the world as it stands");
    assert_eq!(v.frame.as_deref(), Some(&frame));
    h.tick();
    assert!(!h.take().full, "then deltas again");
}

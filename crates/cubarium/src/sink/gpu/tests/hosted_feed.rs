//! RF-SWITCH checkpoint 1: **the hosted pack thread's lists, as the presenter adopts them,
//! build the live world.** The session's side is driven by hand through the real
//! [`LiveHook`] (its producer, the copier, the snapshots); the pack thread, the encoder and
//! the presenter's adoptions are the hosted renderer's own. The image is the one the
//! presenter's sink builds from the install's whole lists and every adopted packet's
//! ([`super::super::prepared::Split::feed_image`]); the oracle is RF-ENCODE's
//! ([`assert_live`]): lanes against a fresh quantisation, marks and instances against a
//! fresh encoder's whole packet of the same world.
#![forbid(unsafe_code)]

use super::*;
use super::super::encode::tests::{Rig, assert_live, config, script};
use cubarium_voxel::config::Topology;

/// A hosted renderer on a small lit presentation config of its own.
fn host(name: &str) -> Hosted {
    let dir = std::env::temp_dir().join(format!("cubarium-hosted-feed-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("feed.toml");
    std::fs::write(&config, "tilt_degrees = 30.0\npx_per_voxel = 4\nlighting = \"lit\"\ntextures = false\nvine_tiles = false\n\n[light]\nsky_fade_s = 0.2\n").unwrap();
    let root = crate::manifest_dir().join("../..");
    let host = Hosted::new(HostedOptions { config, root, screen: (160, 96), fps: 120.0, highlight_mix: 0.4 });
    let _ = std::fs::remove_dir_all(&dir);
    host.expect("a hosted renderer")
}

fn clock(r: &Rig, stepped: u64) -> HookClock {
    HookClock { tick: r.world.tick(), stepped, speed: 1.0, paused: false }
}

/// Until (bounded) the presenter has adopted the version of `tick` of the world installed
/// as `generation`, frames taken meanwhile.
fn adopted(host: &Hosted, generation: u64, tick: u64, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        if let Some(e) = host.error() {
            panic!("{what}: the renderer failed: {e}");
        }
        while host.take_frame().is_some() {}
        let at = host.shared.sink.lock().ok().and_then(|g| g.as_ref().filter(|st| st.generation == generation).map(|st| st.sink.staged_tick));
        if at == Some(Some(tick)) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: tick {tick} of world {generation} not adopted (at {at:?})");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The installed world's generation.
fn generation(host: &Hosted) -> u64 {
    host.shared.sink.lock().unwrap().as_ref().map(|st| st.generation).expect("a world installed")
}

/// The presenter's image, how many lists it staged, the models and config the hosted
/// encoder draws with, and the clock it last encoded at.
fn image(host: &Hosted) -> (super::super::encode::FeedImage, u64, Arc<crate::voxel::model::ModelLibrary>, f64) {
    let now = host.shared.pack_side.lock().unwrap().as_ref().map(|s| s.feed_now()).expect("a pack side");
    let g = host.shared.sink.lock().unwrap();
    let st = g.as_ref().expect("a world installed");
    let split = st.sink.split().expect("split");
    let lib = st.sink.packer.models.clone().expect("the baked models");
    (split.feed_image.clone(), split.lists_staged, lib, now)
}

/// **After N adoptions the adopted lists are the live world; a new world resyncs whole.**
/// A ring world is installed (its whole lists staged at once) and moved through RF-ENCODE's
/// script (births, deaths, a carcass, digs, a build, showers, ten-tick steps), each version
/// posted through the live hook and adopted before the next; the presenter's image then
/// equals the live world. Then a version of it is posted and, before it can be adopted, a
/// second world is installed (a generation reset): the old world's packets in flight are
/// dropped, the new renderer starts from the new world's whole lists, and after its own
/// adoptions its image is that world. Rejects a hook that posts no records (lanes stale),
/// an encoder whose packets are not carried or not adopted, a packet that waited for the
/// light and lost its lists, and an old world's lists landing on the new one.
#[test]
fn the_adopted_lists_build_the_live_world_and_a_new_world_resyncs() {
    let _queues = super::super::super::light::preview_queues();
    if let Err(e) = crate::sink::gpu::open_device() {
        eprintln!("skipped: no GPU device: {e:#}");
        return;
    }
    let host = host("live");
    let mut hook = host.hook();
    let mut first = Rig::new(&config(Topology::Ring));
    hook.installed(&first.world, &first.flora, &first.fauna, clock(&first, 0));
    let g1 = generation(&host);
    let (_, staged, _, _) = image(&host);
    assert_eq!(staged, 1, "the install stages the whole lists");
    for t in 0..16 {
        let before = first.world.tick();
        script(&mut first, t);
        hook.period(&first.world, &first.flora, &first.fauna, true, clock(&first, first.world.tick() - before));
        adopted(&host, g1, first.world.tick(), &format!("first world, version {t}"));
    }
    let (img, staged, lib, now) = image(&host);
    assert!(staged > 8, "packets carried lists ({staged} staged)");
    assert!(img.instances.values().any(|r| r.alive() && !r.leaving()) && img.instances.values().any(|r| r.leaving()), "fixture: stands drawn as instances, cleared ones leaving");
    assert_live(&img, &host.shared.cfg, &lib, &first.world, &first.flora, &first.fauna, now, "after the first world's adoptions");

    // A version posted, and a new world installed before it is adopted.
    script(&mut first, 16);
    hook.period(&first.world, &first.flora, &first.fauna, true, clock(&first, 1));
    let mut second = Rig::new(&cubarium_voxel::Config { width: 40, ..config(Topology::Ring) });
    for t in 0..4 {
        script(&mut second, t);
    }
    hook.installed(&second.world, &second.flora, &second.fauna, clock(&second, 0));
    let g2 = generation(&host);
    assert!(g2 > g1, "a new generation");
    for t in 4..10 {
        let before = second.world.tick();
        script(&mut second, t);
        hook.period(&second.world, &second.flora, &second.fauna, true, clock(&second, second.world.tick() - before));
        adopted(&host, g2, second.world.tick(), &format!("second world, version {t}"));
    }
    let (img, _, lib, now) = image(&host);
    assert_live(&img, &host.shared.cfg, &lib, &second.world, &second.flora, &second.fauna, now, "after the new world's adoptions");
}

//! STEP3-POSES-TESTS: independent checks of the animal pose publication (package A).
//!
//! Expectations come from the package's contract, not from this implementation's output:
//! a paused edit replaces the drawn sample and play resumes from it; a body keeps its key
//! and model index when another animal leaves; a reappearing id is one body at its own
//! place; with no world version adopted, each new sample (one with a model the presenter
//! has not seen too) is drawn at its own newest pose and uploads no terrain; a new world at
//! the same tick draws and offers for picking none of the old world's figures.
//! Time is supplied: the playback clock takes explicit instants, and the hosted cases set
//! each sample's capture instant well in the past so the pose clock is held at the newest
//! sample (the hosted presenter reads `Instant::now()` itself; see the report).
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::encode::tests::{Rig, config};
use crate::voxel::figure::{FigureConfig, FigureTrack, Movement};
use std::time::Duration;

/// Positions are voxels in f32/f64; the interpolations here are exact halves and ends, so
/// only rounding separates the drawn value from the expected one.
const EPS: f32 = 1e-3;

/// The presenter's side of the hand-off as the contract states it: every sample newer than
/// the one played goes on the track and the playback clock, in order.
fn take(pair: &Pair, generation: u64, play: &mut Playback, track: &mut FigureTrack, paused: bool) -> Vec<(u64, u64)> {
    let mut got = Vec::new();
    for s in pair.after(generation, play.sequence()).into_iter().flatten() {
        got.push((s.sequence, s.tick));
        track.push(s.tick, &s.specs, s.sim_s);
        play.apply(s, paused);
    }
    got
}

/// Requirement 4: a paused edit of a tick the presenter already drew replaces it (only the
/// edit is new to the reader), the held picture shows the edit and not the tick before it,
/// and play resumes from the edit, not from the replaced original.
#[test]
fn indep_a_paused_edit_of_a_drawn_tick_replaces_it_and_play_resumes_from_the_edit() {
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let mut producer = Producer::new(&VoxelConfig::default(), &c, None);
    let cfg = FigureConfig { movement: Movement::Smooth, subpixel: true, ..Default::default() };
    let mut track = FigureTrack::new(cfg, c.width);
    let mut play = Playback::default();
    let mut pair = Pair::default();
    let base = Instant::now();
    let mut roster = rig.fauna.view().animals.to_vec();
    let id = roster[0].id;
    let hz = f64::from(TICK_HZ);
    let mut make = |seq: u64, tick: u64, x: f64| {
        roster[0].pose.x = x * c.voxel_m;
        let fauna = FaunaView { animals: &roster, ..rig.fauna.view() };
        producer.build(1, seq, tick, base + Duration::from_secs_f64(tick as f64 / hz), fauna)
    };
    let x_of = |track: &mut FigureTrack, t: f64, models: &figure::FigureModels| {
        let (_, picks) = track.frame(t, None, models);
        let mine: Vec<f32> = picks.iter().filter(|p| p.id == id).map(|p| p.pos[0]).collect();
        assert_eq!(mine.len(), 1, "one body for the animal at t {t}: {mine:?}");
        mine[0]
    };
    pair.reset(1, Some(make(1, 3, 1.0)));
    pair.publish(make(2, 4, 2.0));
    assert_eq!(take(&pair, 1, &mut play, &mut track, false), vec![(1, 3), (2, 4)]);
    // Paused at tick 4, the viewer moves the animal: the same tick again, a newer sequence.
    pair.publish(make(3, 4, 7.0));
    assert_eq!(take(&pair, 1, &mut play, &mut track, true), vec![(3, 4)], "only the edit is new to a reader that drew tick 4");
    let held = play.time(base + Duration::from_secs(5), 0.0).unwrap();
    let models = play.latest.as_ref().unwrap().models.clone();
    let x = x_of(&mut track, held, &models);
    assert!((x - 7.0).abs() < EPS, "the paused picture shows the edit (7), not tick 3 (1) nor the replaced original (2): {x}");
    // Still paused, more frames: nothing moves.
    let again = play.time(base + Duration::from_secs(9), 0.0).unwrap();
    assert_eq!(again, held, "a paused pose clock holds");
    // Resumed: tick 5 at x 8, half a tick after its capture instant.
    pair.publish(make(4, 5, 8.0));
    assert_eq!(take(&pair, 1, &mut play, &mut track, false), vec![(4, 5)]);
    let t = play.time(base + Duration::from_secs_f64(5.5 / hz), hz).unwrap();
    let models = play.latest.as_ref().unwrap().models.clone();
    let x = x_of(&mut track, t, &models);
    assert!((x - 7.5).abs() < EPS, "half way from the edit (7) to tick 5 (8), not from the replaced original (2): {x} at t {t}");
}

/// Requirement 3 and 5: one owner interns models append-only, so a later animal's keys and
/// model indices survive an earlier animal leaving, every drawn figure's cells are inside
/// the newest sample's cumulative models; and an id that comes back is one body at its new
/// place, never also a fading copy at the old one nor a glide from it.
#[test]
fn indep_a_departure_shifts_no_other_body_and_a_returning_id_is_one_body_at_its_new_place() {
    use cubarium_voxel_fauna::{Founder, State};

    let c = Config { voxel_m: 0.25, ..config(cubarium_voxel::Topology::Torus) };
    let rig = Rig::new(&c);
    let library = ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    let mut producer = Producer::new(&VoxelConfig::default(), &c, Some(Arc::new(library)));
    let first = rig.fauna.view().animals.to_vec();
    let a = first[0].clone();
    let mut b = a.clone();
    b.id = a.id + 1000;
    b.founder = Some(Founder::Lanternjaw);
    b.founder_state.lure = 1.0;
    b.state = State::Walking;
    b.pose.x = 20.0 * c.voxel_m;
    let base = Instant::now();
    let mut build = |seq: u64, tick: u64, roster: &[Animal]| {
        let fauna = FaunaView { animals: roster, ..rig.fauna.view() };
        producer.build(4, seq, tick, base, fauna)
    };
    let s1 = build(1, 1, &[a.clone(), b.clone()]);
    let s2 = build(2, 2, std::slice::from_ref(&b));
    let keys = |s: &Sample, id: u64| {
        let mut k: Vec<_> = s.specs.iter().filter(|p| p.key.0 == id).map(|p| (p.key, p.model)).collect();
        k.sort_by_key(|e| e.0);
        k
    };
    let b1 = keys(&s1, b.id);
    assert!(b1.iter().any(|e| e.0 == (b.id, 1)), "fixture: the lanternjaw has a lure figure: {b1:?}");
    assert_eq!(keys(&s2, b.id), b1, "the lanternjaw's figures keep their keys and models when the browser leaves");
    assert!(keys(&s1, a.id).len() == 1 && keys(&s2, a.id).is_empty(), "fixture: the browser is drawn, then gone");
    assert!(s2.revision >= s1.revision, "the model library never shrinks ({} then {})", s1.revision, s2.revision);
    assert_eq!(&s2.models.voxels()[..s1.revision], &s1.models.voxels()[..s1.revision], "earlier model cells are a fixed prefix");
    // The browser comes back far from where it left, within its fade-out.
    let mut back = a.clone();
    back.pose.x = (a.pose.x / c.voxel_m + 12.0) * c.voxel_m;
    let s3 = build(3, 3, &[back.clone(), b.clone()]);
    let mut track = FigureTrack::new(FigureConfig { movement: Movement::Smooth, subpixel: true, ..Default::default() }, c.width)
        .wrapping_z(Some(c.depth));
    for s in [&s1, &s2, &s3] {
        track.push(s.tick, &s.specs, s.sim_s);
    }
    let (_, picks) = track.frame(3.5, None, &s3.models);
    for f in &picks {
        assert!(f.count > 0 && f.first as usize + f.count as usize <= s3.revision, "figure {} names cells inside the sample's models", f.id);
    }
    let browser: Vec<_> = picks.iter().filter(|f| f.id == a.id).collect();
    assert_eq!(browser.len(), 1, "one body for the returning id: {:?}", browser.iter().map(|f| f.pos).collect::<Vec<_>>());
    let want = s3.specs.iter().find(|s| s.key == (a.id, 0)).unwrap().pos;
    assert!((browser[0].pos[0] - want[0] as f32).abs() < EPS, "drawn at its new place {}, not from its old one {}: {:?}", want[0], a.pose.x / c.voxel_m, browser[0].pos);
    assert_eq!(picks.iter().filter(|f| f.id == b.id).count(), 2, "the lanternjaw's body and lure stay drawn");
}

/// The implementer's hosted setup: no pack worker, so the installed world is the only world
/// version; the presenter is driven by hand through `present`.
pub(super) fn hosted() -> crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost {
    use super::super::{Hosted, HostedOptions};
    let manifest = crate::manifest_dir();
    let mut host = crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost::from(Hosted::new(HostedOptions {
        config: manifest.join("voxel.example.toml"), root: manifest.join("../.."),
        screen: (96, 64), fps: 60.0, highlight_mix: 0.4,
    }).unwrap());
    host.shared.shutdown();
    let shared = Arc::get_mut(&mut host.shared).unwrap();
    shared.quit.store(false, std::sync::atomic::Ordering::SeqCst);
    shared.packing.store(true, std::sync::atomic::Ordering::SeqCst);
    shared.cfg = VoxelConfig {
        lighting: Lighting::Lit, textures: false, vine_tiles: false, px_per_voxel: 4, ..Default::default()
    };
    host
}

/// Free camera on, render core built, a few frames drawn.
pub(super) fn first_frames(host: &super::super::Hosted) {
    use cubarium_gpu::wgpu_backend::render_core::{CoreLook, Primary};
    assert!(host.error().is_none(), "{:?}", host.error());
    host.set_free(true);
    host.free_set_look(CoreLook { primary: Primary::Ray, ..Default::default() });
    host.free_set_sync(true);
    host.shared.present(true).unwrap();
    if let Some((gpu, layout, params)) = host.shared.core_job.lock().unwrap().take() {
        super::super::warm::build_core(&gpu, &layout, &params);
    }
    for _ in 0..4 {
        host.shared.present(true).unwrap();
    }
}

/// Requirements 1, 2, 3 and 6 through the real presenter: the world held at its install
/// (no version adopted) and the clock running, each new sample is drawn at its own newest
/// pose (the pose clock holds there, a capture long past), a sample bringing a model the
/// presenter lacks is drawn within a few frames with its cells in that frame's pick list,
/// no frame uploads terrain or applies a world version, and an earlier frame's pick lookup
/// still names that frame's own position.
#[test]
fn indep_with_the_world_held_each_sample_and_a_new_model_draw_at_their_newest_pose() {
    use cubarium_voxel_fauna::{Founder, State};

    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let host = hosted();
    let mut hook = host.hook();
    let tick0 = rig.world.tick();
    let running = cubarium_session::HookClock { tick: tick0, stepped: 0, speed: 1.0, paused: false };
    hook.installed(&rig.world, &rig.flora, &rig.fauna, running);
    // This test is the only producer: the hosted worker goes, its pair restarts from ours.
    host.shared.pose_worker.lock().unwrap().take();
    let (generation, lib) = {
        let g = host.shared.sink.lock().unwrap();
        let st = g.as_ref().unwrap();
        assert!(st.sink.packer.published_poses, "fixture: a fed world publishes its poses");
        (st.generation, st.sink.packer.models.clone())
    };
    let mut producer = Producer::new(&host.shared.cfg, &c, lib);
    let past = Instant::now().checked_sub(Duration::from_secs(30)).unwrap();
    let mut roster = rig.fauna.view().animals.to_vec();
    let id = roster[0].id;
    let x0 = roster[0].pose.x / c.voxel_m;
    let initial = producer.build(generation, 1, tick0, past, rig.fauna.view());
    host.shared.poses.lock().unwrap().reset(generation, Some(initial));
    first_frames(&host);
    let before = {
        let g = host.shared.sink.lock().unwrap();
        let st = g.as_ref().unwrap();
        assert!(st.sink.frames > 0, "fixture: the installed world drew");
        (st.sink.renderer.upload_totals(), st.sink.feed_world.as_ref().unwrap().applied)
    };
    let drawn = |want_id: u64| -> (u64, Vec<[f32; 3]>, bool) {
        let g = host.shared.sink.lock().unwrap();
        let st = g.as_ref().unwrap();
        assert_eq!(st.sink.split().unwrap().adopted, 0, "no world version adopted");
        assert_eq!(st.sink.renderer.upload_totals(), before.0, "a pose-only frame uploads no world images");
        assert_eq!(st.sink.feed_world.as_ref().unwrap().applied, before.1, "a pose-only frame applies no world version");
        let (tag, figs) = st.free_figures.back().expect("a submitted frame's figures").clone();
        for f in &figs.figures {
            assert!(f.count > 0 && (f.first + f.count) as usize <= figs.voxels.len(), "figure {} names cells inside its frame's pick list", f.id);
        }
        let newest = host.shared.figures.lock().unwrap().clone().expect("the newest frame's figures for picking");
        let same = Arc::ptr_eq(&newest, &figs) || newest.figures.iter().map(|f| (f.id, f.pos)).eq(figs.figures.iter().map(|f| (f.id, f.pos)));
        (tag, figs.figures.iter().filter(|f| f.id == want_id).map(|f| f.pos).collect(), same)
    };
    let mut tags = Vec::new();
    for k in 1..=3u64 {
        roster[0].pose.x = (x0 + 2.0 * k as f64) * c.voxel_m;
        let fauna = FaunaView { animals: &roster, ..rig.fauna.view() };
        let s = producer.build(generation, 1 + k, tick0 + k, past, fauna);
        let want = s.specs.iter().find(|s| s.key == (id, 0)).unwrap().pos;
        host.shared.poses.lock().unwrap().publish(s);
        host.shared.present(true).unwrap();
        let (tag, at, same) = drawn(id);
        assert_eq!(at.len(), 1, "sample {k}: one body: {at:?}");
        assert!((at[0][0] - want[0] as f32).abs() < EPS, "sample {k}: drawn at its newest x {} (held there, never before it): {:?}", want[0], at[0]);
        assert!(same, "sample {k}: picking reads the frame just drawn");
        tags.push((tag, want[0] as f32));
    }
    // A Lanternjaw arrives: a model the presenter has not had.
    let mut newcomer = roster[0].clone();
    newcomer.id = id + 1000;
    newcomer.founder = Some(Founder::Lanternjaw);
    newcomer.founder_state.lure = 1.0;
    newcomer.state = State::Walking;
    newcomer.pose.x = (x0 + 10.0) * c.voxel_m;
    roster.push(newcomer.clone());
    let had = host.shared.poses.lock().unwrap().newest.as_ref().unwrap().revision;
    let fauna = FaunaView { animals: &roster, ..rig.fauna.view() };
    let s = producer.build(generation, 5, tick0 + 4, past, fauna);
    assert!(s.revision > had, "fixture: the newcomer brings model cells ({had} then {})", s.revision);
    let want = s.specs.iter().find(|s| s.key == (newcomer.id, 0)).unwrap().pos;
    host.shared.poses.lock().unwrap().publish(s);
    let mut seen = None;
    for frame in 0..4 {
        host.shared.present(true).unwrap();
        let (_, at, _) = drawn(newcomer.id);
        if !at.is_empty() {
            seen = Some((frame, at));
            break;
        }
    }
    let (frame, at) = seen.expect("the newcomer is drawn within four frames of its sample");
    assert!(at.iter().any(|p| (p[0] - want[0] as f32).abs() < EPS), "frame {frame}: the newcomer at its newest x {}: {at:?}", want[0]);
    // Each earlier frame kept its own figures: its pick resolves where that frame drew.
    let g = host.shared.sink.lock().unwrap();
    let st = g.as_ref().unwrap();
    for (tag, x) in tags {
        let figs = st.figures_at(tag).expect("an earlier frame still kept");
        let f = figs.figures.iter().find(|f| f.id == id).unwrap();
        assert!((f.pos[0] - x).abs() < EPS, "frame {tag} picks its own position {x}, not a newer one: {:?}", f.pos);
    }
}

/// Requirement 4 through the real hook and presenter: a new world installed at the same tick,
/// with an animal of the same id elsewhere. Until its first frame nothing is offered for
/// picking, a late sample of the old world is refused, and the frames draw the animal only
/// where the new world has it.
#[test]
fn indep_a_new_world_at_the_same_tick_draws_and_picks_none_of_the_old_worlds_figures() {
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};

    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let host = hosted();
    let mut hook = host.hook();
    let tick = rig.world.tick();
    let paused = cubarium_session::HookClock { tick, stepped: 0, speed: 1.0, paused: true };
    hook.installed(&rig.world, &rig.flora, &rig.fauna, paused);
    first_frames(&host);
    let old = rig.fauna.view().animals[0].clone();
    let x_old = old.pose.x / c.voxel_m;
    let (old_generation, stale) = {
        let g = host.shared.sink.lock().unwrap();
        let st = g.as_ref().unwrap();
        let figs = host.shared.figures.lock().unwrap().clone().expect("fixture: the old world's figures");
        assert!(figs.figures.iter().any(|f| f.id == old.id && (f.pos[0] - x_old as f32).abs() < 1.0), "fixture: the old animal drawn near x {x_old}");
        let mut stale = (**host.shared.poses.lock().unwrap().newest.as_ref().unwrap()).clone();
        stale.sequence += 100;
        (st.generation, stale)
    };
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert!(fauna.apply(&rig.world, FaunaCommand::IntroduceFounder { x: 22, z: 1, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let new = fauna.view().animals[0].clone();
    assert_eq!(new.id, old.id, "fixture: the new world's animal reuses the old id");
    let x_new = new.pose.x / c.voxel_m;
    assert!((x_new - x_old).abs() > 8.0, "fixture: far apart ({x_old}, {x_new})");
    hook.installed(&rig.world, &rig.flora, &fauna, paused);
    let generation = host.shared.sink.lock().unwrap().as_ref().unwrap().generation;
    assert_ne!(generation, old_generation);
    assert!(host.shared.figures.lock().unwrap().is_none(), "no old figure is offered for picking before the new world draws");
    {
        let mut pair = host.shared.poses.lock().unwrap();
        pair.publish(stale);
        let got = pair.after(generation, 0);
        assert!(got.iter().flatten().all(|s| s.generation == generation), "only the new world's samples");
        let newest = got[1].as_ref().expect("the new world's install sample");
        let p = newest.specs.iter().find(|s| s.key == (new.id, 0)).unwrap().pos;
        assert!((p[0] - x_new).abs() < 1.0, "the install sample is the new world's ({} vs {x_new})", p[0]);
    }
    first_frames(&host);
    let g = host.shared.sink.lock().unwrap();
    let st = g.as_ref().unwrap();
    assert!(!st.free_figures.is_empty(), "the new world drew");
    for (tag, figs) in &st.free_figures {
        for f in figs.figures.iter().filter(|f| f.id == new.id) {
            assert!((f.pos[0] - x_new as f32).abs() < 1.0, "frame {tag}: the id drawn only where the new world has it ({x_new}), not at {x_old}: {:?}", f.pos);
        }
        assert!(figs.figures.iter().any(|f| f.id == new.id), "frame {tag}: the new world's animal is drawn");
    }
    let picked = host.shared.figures.lock().unwrap().clone().expect("the new world's figures for picking");
    assert!(picked.figures.iter().all(|f| f.id != old.id || (f.pos[0] - x_new as f32).abs() < 1.0), "picking reads the new world only");
}

// EDITOR-VANISH-TESTS: a running death and a paused edit close together in the hand-off.
#[path = "animal_poses_vanish_independent.rs"]
mod vanish_independent;

//! PIC-TESTS (independent pass on POSE-PAR): the figure walk split into runs over threads
//! ([`FigureTrack::frame_on`]) draws exactly what the walk on one thread ([`FigureTrack::frame`])
//! draws, for any thread count, through the roster changes its author listed as uncovered:
//! an arrival reset into its old slot, a death that empties the last slot (the swap-remove
//! moving another figure's slot), model swaps expiring between pictures, a world reload (the
//! tick going back), and rosters of one figure, of fewer than one run (256) and at the run
//! boundaries (255, 256, 257, 512, 513, 768).
//!
//! Beside the serial walk, two oracles of their own: picks and the unposed come in key order,
//! each live figure exactly once (posed or unposed); and every posed figure's tile points at its
//! own colours in the joined palette (each id's palette is distinct and of 1 to 3 entries).
use super::*;

fn palette(id: u64) -> Vec<PaletteEntry> {
    (0..1 + id % 3).map(|k| PaletteEntry { base: [id as f32, k as f32, 0.5], emit: None }).collect()
}

fn models() -> (FigureModels, [ModelId; 3]) {
    let mut models = FigureModels::default();
    let mut m = |key: u64| {
        models
            .intern(key, || {
                ((0..key as i32).map(|i| Cell { offset: [0, i, 0], paint: Paint::Flat, class: CLASS_NONE, head: false, glyph: 0, bone: 0 }).collect(), 0)
            })
            .unwrap()
    };
    let ids = [m(1), m(2), m(3)];
    (models, ids)
}

/// Figure `id` at `tick`: moving and turning; on model `which` of the three.
fn spec(id: u64, tick: u64, model: ModelId) -> Spec {
    let t = tick as f64;
    Spec {
        key: (id, (id % 2) as u8),
        model,
        pos: [((id * 37) % 256) as f64 + 0.25 * t, 2.0, ((id * 11) % 300) as f64 + 0.1 * t],
        orient: Orient::Ground(0.4 * t + id as f64),
        palette: palette(id),
        pose: None,
        clips: Vec::new(),
        aim: None,
    }
}

/// What a picture gave: the frame, picks, the unposed, and the figures marked drawn after it.
type Shot = (FigureFrame, Vec<PickFigure>, Vec<(u64, [f32; 3])>, Vec<(u64, u8)>);

/// The ground x 0..120 (of 256) and z 0..400 in view, the light from above, `follow` posed
/// anywhere: about half of a roster is left unposed.
fn half_keep(follow: u64) -> FigureKeep {
    FigureKeep { grounds: vec![([0.0, 120.0], [0.0, 400.0])], height: 32.0, toward: [0.0, 1.0, 0.0], margin: 2.0, always: vec![follow], sight: None }
}

/// The scenario on a roster of `n`, each picture walked by `walk`; the ids alive at each
/// picture (in the newest tick pushed).
fn scenario(n: u64, cfg: &FigureConfig, m: [ModelId; 3], walk: &mut dyn FnMut(&mut FigureTrack, f64, Option<FigureKeep>, Option<(u64, f32)>) -> Shot) -> Vec<(Shot, Vec<u64>)> {
    let mut track = FigureTrack::new(cfg.clone(), 256);
    let mut out = Vec::new();
    let ids: Vec<u64> = (0..n).map(|i| 3 * i + 1).collect();
    let now = |tick: u64| tick as f64 / f64::from(cubarium_voxel::TICK_HZ);
    let mut alive: Vec<u64>;
    let mut shoot = |track: &mut FigureTrack, t: f64, keep: bool, alive: &[u64], out: &mut Vec<(Shot, Vec<u64>)>| {
        let follow = alive.get(alive.len() / 2).copied().unwrap_or(0);
        let highlight = alive.first().map(|&id| (id, 0.5));
        let shot = walk(track, t, keep.then(|| half_keep(follow)), highlight);
        out.push((shot, alive.to_vec()));
    };
    let roster = |tick: u64, alive: &[u64], model: &dyn Fn(u64) -> ModelId| -> Vec<Spec> {
        // the tick's list in no particular order
        alive.iter().rev().map(|&id| spec(id, tick, model(id))).collect()
    };
    // Tick 10: everyone, on model 0.
    alive = ids.clone();
    track.push(10, &roster(10, &alive, &|_| m[0]), now(10));
    shoot(&mut track, 10.0, true, &alive, &mut out);
    shoot(&mut track, 10.0, true, &alive, &mut out); // the same clock: everything posed
    // Tick 11: every 7th swaps to model 1 (its swap ends 0.3 s on: at clock 17).
    let swap11 = |id: u64| if id % 7 == 0 { m[1] } else { m[0] };
    track.push(11, &roster(11, &alive, &swap11), now(11));
    shoot(&mut track, 11.1, true, &alive, &mut out);
    shoot(&mut track, 11.4, false, &alive, &mut out);
    // Tick 12: every 13th dies (fading out); every 5th swaps to model 2 (ends at clock 18).
    let swap12 = |id: u64| if id % 5 == 0 { m[2] } else { swap11(id) };
    alive.retain(|id| id % 13 != 0);
    track.push(12, &roster(12, &alive, &swap12), now(12));
    shoot(&mut track, 12.3, true, &alive, &mut out);
    // Tick 13, an edit to a paused world (dropped at once, no fade): the figure in the last
    // slot dies, and one in the middle, so the swap-remove moves the last slots' figures.
    let last = track.live.last().map(|l| l.key.0);
    let middle = track.live.get(track.live.len() / 2).map(|l| l.key.0);
    alive.retain(|id| Some(*id) != last && Some(*id) != middle);
    // one of the faders is also gone from this tick, so it is dropped here too
    track.push_as(13, &roster(13, &alive, &swap12), now(13), true);
    if let Some(last) = last {
        assert!(!track.slots.contains_key(&(last, (last % 2) as u8)), "the fixture: the last slot's figure is dropped");
    }
    shoot(&mut track, 13.2, true, &alive, &mut out);
    // Tick 14: the dead of tick 12 come back: the first of them reset (drawn afresh in its
    // old slot, if it still has one), the rest resumed; and a few newborns.
    let back: Vec<u64> = ids.iter().copied().filter(|id| id % 13 == 0).collect();
    let reset = back.first().copied();
    let reset_slot = reset.and_then(|id| track.slots.get(&(id, (id % 2) as u8)).copied());
    alive.extend(back.iter().copied());
    alive.extend((0..3).map(|i| 3 * n + 3 * i + 2));
    alive.sort_unstable();
    let now14 = now(14);
    track.push_poses(14, &roster(14, &alive, &swap12), now14, false, |key| {
        (Some(key.0) == reset).then_some(RosterChange { at: now14, still: false, reset: true })
    });
    if let (Some(id), Some(slot)) = (reset, reset_slot) {
        assert_eq!(track.slots.get(&(id, (id % 2) as u8)), Some(&slot), "the fixture: a reset arrival takes its old slot");
    }
    shoot(&mut track, 14.5, true, &alive, &mut out);
    // Tick 15; pictures either side of clock 17, where tick 11's swaps end and tick 12's go on.
    track.push(15, &roster(15, &alive, &swap12), now(15));
    shoot(&mut track, 16.9, true, &alive, &mut out);
    shoot(&mut track, 17.1, true, &alive, &mut out);
    shoot(&mut track, 18.2, false, &alive, &mut out);
    // A reload: tick 5, another roster (every other id); nothing carries over.
    alive = ids.iter().copied().filter(|id| id % 2 == 0).collect();
    track.push(5, &roster(5, &alive, &|_| m[2]), now(5));
    shoot(&mut track, 5.2, true, &alive, &mut out);
    track.push(6, &roster(6, &alive, &|_| m[1]), now(6));
    shoot(&mut track, 6.6, true, &alive, &mut out);
    out
}

fn serial(track: &mut FigureTrack, t: f64, keep: Option<FigureKeep>, highlight: Option<(u64, f32)>, models: &FigureModels) -> Shot {
    track.keep(keep);
    let (frame, picks) = track.frame(t, highlight, models);
    let mut drawn: Vec<_> = track.drawn_keys().collect();
    drawn.sort_unstable();
    (frame, picks, track.unposed().to_vec(), drawn)
}

/// The oracles of their own on one picture.
fn check_alone(shot: &Shot, alive: &[u64], what: &str) {
    let (frame, picks, unposed, _) = shot;
    let posed: Vec<u64> = picks.iter().map(|p| p.id).collect();
    assert_eq!(frame.figures.iter().map(|f| f.id).collect::<Vec<_>>(), posed, "{what}: picks are the posed figures");
    assert!(posed.windows(2).all(|w| w[0] < w[1]), "{what}: picks not in key order: {posed:?}");
    let left: Vec<u64> = unposed.iter().map(|u| u.0).collect();
    assert!(left.windows(2).all(|w| w[0] < w[1]), "{what}: unposed not in key order: {left:?}");
    for id in alive {
        let n = usize::from(posed.binary_search(id).is_ok()) + usize::from(left.binary_search(id).is_ok());
        assert_eq!(n, 1, "{what}: live figure {id} posed or unposed {n} times");
    }
    for f in &frame.figures {
        if alive.binary_search(&f.id).is_err() {
            continue; // fading out: drawn with its last colours
        }
        let shown = f.b.unwrap_or(f.a);
        let want = palette(f.id);
        let at = shown.palette as usize;
        assert_eq!(frame.palette.get(at..at + want.len()), Some(&want[..]), "{what}: figure {}'s tile points at other colours", f.id);
    }
}

#[test]
fn the_walk_over_threads_draws_what_one_thread_draws_through_roster_changes() {
    let (models, m) = models();
    for cfg in [FigureConfig::default(), FigureConfig { turn: Turn::Steps, turn_blend_s: 0.2, ..FigureConfig::default() }] {
        for n in [1u64, 255, 256, 257, 512, 513, 768] {
            let one = scenario(n, &cfg, m, &mut |tr, t, k, h| serial(tr, t, k, h, &models));
            for (i, (shot, alive)) in one.iter().enumerate() {
                let mut alive = alive.clone();
                alive.sort_unstable();
                check_alone(shot, &alive, &format!("serial, {n} figures, picture {i}"));
            }
            // The scenario draws swaps, fades and unposed figures at every size.
            assert!(one.iter().any(|(s, _)| s.0.figures.iter().any(|f| f.b.is_some())) || n < 7, "{n}: no swap drawn");
            assert!(one.iter().any(|(s, _)| !s.2.is_empty()) || n < 2, "{n}: nothing unposed");
            for threads in [2usize, 3, 4, 8] {
                let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
                let many = scenario(n, &cfg, m, &mut |tr, t, k, h| {
                    tr.keep(k);
                    let (frame, picks) = tr.frame_on(t, h, &models, Some(&pool), threads);
                    let mut drawn: Vec<_> = tr.drawn_keys().collect();
                    drawn.sort_unstable();
                    (frame, picks, tr.unposed().to_vec(), drawn)
                });
                assert_eq!(many.len(), one.len());
                for (i, ((a, _), (b, _))) in one.iter().zip(&many).enumerate() {
                    let what = format!("{cfg:?}\n{n} figures, {threads} threads, picture {i}");
                    assert!(a.0 == b.0, "{what}: the frames differ");
                    assert!(a.1 == b.1, "{what}: the picks differ");
                    assert!(a.2 == b.2, "{what}: the unposed differ");
                    assert_eq!(a.3, b.3, "{what}: the figures marked drawn differ");
                }
            }
        }
    }
}

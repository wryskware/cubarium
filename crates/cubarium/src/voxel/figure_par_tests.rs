//! POSE-PAR: the figure walk split over threads ([`FigureTrack::frame_on`]) draws exactly what
//! the walk on one thread draws, whatever the thread count.
use super::*;

/// A roster of `n` animals over `ticks` ticks: each tick some are born and some die, some
/// change model (a swap, some far enough to glide), all move and turn; bodies cycle through
/// one-cell models with palettes of 1..3 entries and a rigged model playing a loop.
struct Roster {
    plain: Vec<ModelId>,
    rigged: Option<ModelId>,
}

impl Roster {
    fn specs(&self, tick: u64, n: u64) -> Vec<Spec> {
        let mut out = Vec::new();
        // ids born at tick/3 * 7 .. and living ~ n ids: a window that slides (births, deaths)
        let first = tick * 37;
        for id in first..first + n {
            // every 11th id skips this tick (comes and goes)
            if (id + tick) % 11 == 0 {
                continue;
            }
            let k = id as usize;
            // a model swap every few ticks for some; the rigged one for every 5th id
            let model = match (self.rigged, k % 5) {
                (Some(r), 0) => r,
                _ => self.plain[(k + (tick as usize / 2) * usize::from(k % 3 == 0)) % self.plain.len()],
            };
            let t = tick as f64;
            let x = ((id * 13) % 256) as f64 + 0.3 * t + if k % 17 == 0 && tick % 2 == 0 { 9.0 } else { 0.0 };
            let z = ((id * 29) % 200) as f64 + 0.2 * t;
            let palette = (0..1 + k % 3).map(|i| PaletteEntry { base: [i as f32, 0.5, 0.25], emit: None }).collect();
            let clips = if Some(model) == self.rigged {
                vec![ClipSpec { clip: 0, tick, weight: 1.0, rate: 0.0, phase_s: (id % 7) as f64 * 0.13, action: None }]
            } else {
                Vec::new()
            };
            out.push(Spec {
                key: (id, (k % 4 == 1) as u8),
                model,
                pos: [x, 2.0 + (k % 3) as f64, z],
                orient: Orient::Ground(0.37 * t + k as f64),
                palette,
                pose: None,
                clips,
                aim: None,
            });
        }
        // the tick's list in no particular order
        out.reverse();
        out
    }
}

fn roster(models: &mut FigureModels) -> Roster {
    let plain = (1..=4)
        .map(|key| {
            models
                .intern(key, || {
                    let cells = (0..key as i32)
                        .map(|i| Cell { offset: [i, 0, 0], paint: Paint::Flat, class: CLASS_NONE, head: false, glyph: 0, bone: 0 })
                        .collect();
                    (cells, 0)
                })
                .unwrap()
        })
        .collect();
    // A real rig (the frondgrazer's), so the joined bones lists are tested too.
    let root = crate::manifest_dir().join("../../assets/voxel-models");
    let rigged = ModelLibrary::load(&root, 0.25).ok().and_then(|lib| {
        let rig = lib.rig(Founder::Browser)?.clone();
        let model = lib.animal(Founder::Browser)?;
        let (cells, _) = baked(&model.bins[0].cells, None, Some((&rig, 0)));
        models.intern_rigged(100, Some((rig, 0)), || (cells, 0))
    });
    Roster { plain, rigged }
}

/// A keep that shows x 0..100 of a world 256 round (the rest unposed), the light straight
/// down, and animal `follow` posed wherever it is.
fn keep(follow: u64) -> FigureKeep {
    FigureKeep { grounds: vec![([0.0, 100.0], [0.0, 200.0])], height: 32.0, toward: [0.0, 1.0, 0.0], margin: 2.0, always: vec![follow], sight: None }
}

type Drawn = (FigureFrame, Vec<PickFigure>, Vec<(u64, [f32; 3])>);

/// Every frame of the roster for `cfg`, walked in `threads` runs on a pool of that many
/// threads (`None`: [`FigureTrack::frame`]), and every figure's drawn state after.
fn walk(cfg: &FigureConfig, threads: Option<usize>) -> (Vec<Drawn>, Vec<(u64, u8)>) {
    let mut models = FigureModels::default();
    let roster = roster(&mut models);
    assert!(roster.rigged.is_some(), "the baked library's rig");
    let pool = threads.map(|n| rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap());
    let mut track = FigureTrack::new(cfg.clone(), 256);
    let mut out = Vec::new();
    let n = 3000;
    for tick in 100..108u64 {
        track.push(tick, &roster.specs(tick, n), tick as f64 / 20.0);
        // A clock between the ticks, then the same clock again (a paused world poses all).
        for (i, f) in [0.25, 0.6, 0.6, 0.95].into_iter().enumerate() {
            let t = tick as f64 + f;
            if i != 2 || tick % 2 == 0 {
                track.keep(Some(keep(tick * 37 + 5)));
            }
            let highlight = Some((tick * 37 + 8, 0.5));
            let (frame, picks) = match (&pool, threads) {
                (Some(p), Some(k)) => track.frame_on(t, highlight, &models, Some(p), k),
                _ => track.frame(t, highlight, &models),
            };
            out.push((frame, picks, track.unposed().to_vec()));
        }
    }
    let mut drawn: Vec<_> = track.drawn_keys().collect();
    drawn.sort_unstable();
    (out, drawn)
}

#[test]
fn the_walk_over_threads_draws_what_one_thread_draws() {
    for cfg in [
        FigureConfig::default(),
        FigureConfig { turn: Turn::Steps, turn_blend_s: 0.2, ..FigureConfig::default() },
        FigureConfig { movement: Movement::Stepped, stepped_turn_blend_s: 0.1, ..FigureConfig::default() },
    ] {
        let (one, one_drawn) = walk(&cfg, None);
        // the roster exercises what the joins move: bones, palettes of several entries,
        // cross-fades, unposed figures, fades
        let all = || one.iter().map(|d| &d.0);
        assert!(all().any(|f| !f.bones.is_empty()), "rigged figures drawn");
        assert!(all().any(|f| f.figures.iter().any(|i| i.b.is_some())), "swaps or step blends drawn");
        assert!(all().any(|f| f.figures.iter().any(|i| i.alpha < 1.0)), "fades drawn");
        assert!(one.iter().any(|d| !d.2.is_empty()), "some unposed");
        assert!(one.iter().all(|d| d.0.figures.len() > WALK_RUN * 2), "enough figures for several runs");
        for threads in [1, 2, 4, 8] {
            let (many, many_drawn) = walk(&cfg, Some(threads));
            assert_eq!(many.len(), one.len());
            for (i, (a, b)) in one.iter().zip(&many).enumerate() {
                assert!(a.0 == b.0, "{threads} threads, frame {i}: the figures differ");
                assert!(a.1 == b.1, "{threads} threads, frame {i}: the picks differ");
                assert!(a.2 == b.2, "{threads} threads, frame {i}: the unposed differ");
            }
            assert_eq!(one_drawn, many_drawn, "{threads} threads: the figures marked drawn");
        }
    }
}

/// The runs' palette and bone ranges point at each figure's own entries: joined, every tile's
/// palette starts where its own colours were put, so a later run's figure is not drawn with an
/// earlier one's colours.
#[test]
fn a_joined_runs_tiles_point_at_their_own_palette_and_bones() {
    let mut models = FigureModels::default();
    let roster = roster(&mut models);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    let mut track = FigureTrack::new(FigureConfig::default(), 256);
    let specs = roster.specs(200, 2000);
    track.push(200, &specs, 10.0);
    let (frame, _) = track.frame_on(200.0, None, &models, Some(&pool), 4);
    assert_eq!(frame.figures.len(), specs.len());
    for f in &frame.figures {
        let spec = specs.iter().find(|s| s.key.0 == f.id).unwrap();
        let n = spec.palette.len();
        let at = f.a.palette as usize;
        assert_eq!(&frame.palette[at..at + n], &spec.palette[..], "figure {}'s colours", f.id);
        if let Some((first, count)) = f.a.bones {
            assert!((first + count) as usize <= frame.bones.len());
        }
    }
    // bone ranges tile the list in order, none shared
    let mut next = 0;
    for f in &frame.figures {
        if let Some((first, count)) = f.a.bones {
            assert_eq!(first, next, "figure {}'s bones follow the last one's", f.id);
            next = first + count;
        }
    }
    assert_eq!(next as usize, frame.bones.len());
}

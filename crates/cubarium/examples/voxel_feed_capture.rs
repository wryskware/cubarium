//! `voxel_feed_capture`: the FEED-RIG method trial (`design/handoffs/feeding-motion-rig-2026-10-09.md`):
//! two grown frondgrazers (or, `--founder chorister`, two adult Veilhounds: round 2) cropping
//! on one bout script, headless, lit, real time, in one arm:
//!
//! - `--arm a`: the **flipbook**, the clip re-voxelized at every sampled frame by the bake's
//!   own rule (`scripts/blender/feed_flipbook.py`, its JSON passed with `--flipbook`), drawn
//!   by swapping the model at 30 frames a second (`VoxelGpuSink::set_figure_cells`);
//! - `--arm b`: the bone rig, each cube turned with its bone (`[figures] rig = "turn"`, shipped).
//!
//! `--arm a` without `--flipbook` is today's drawing: the rig off, the baked model standing
//! as it crops (and, asleep, the class-path settle).
//!
//! `--founder loftstrider` (FEED-ROLLOUT, `design/handoffs/feed-rollout-2026-10-10.md`): an
//! adult and a newborn calf side by side, on a longer script — a feeding bout, a short one,
//! then asleep (`State::Asleep`, the rest clip) and awake again.
//!
//! `--founder lanternjaw`: an adult and the smallest bin past the larva (the founder's
//! newborn body, `body_min`, drawn by bin 0), on the frondgrazer's script.
//!
//! `--founder seedporter [--pose stand|ground]`: an adult and a newborn in the pose model
//! it crops in — perched (`seedporter-stand`, each on a one-voxel rock post so its tail
//! hangs below the perch as in a crown) or on the ground (`seedporter-ground`, as at a
//! vine face) — on the frondgrazer's script.
//!
//! `--founder bellwing`: an adult and a newborn hovering (`MobilityMode::Fly`, the mode it
//! sips in) `BW_HOVER_M` over the floor, on the frondgrazer's script. Its model is a
//! specimen of one bin, so the newborn draws the adult's.
//!
//! `--founder capgnawer|littershredder|ripple-snail` (the small ground feeders): an adult and
//! a newborn on the floor, on the frondgrazer's script. The capgnawer and ripple-snail are
//! specimens of one bin, so their newborns draw the adult's; the littershredder's newborn
//! is its founder's smallest bin.
//!
//! `--aim` (FEED-ROLLOUT round 2, loftstrider only): one adult cropping on through four
//! staged bites (`AIM_BITES`: low ahead, high ahead, then level to each side), its last
//! bite set on the body as the sim keeps it (`Animal::bite`), so the clip aims at each.
//! `--models DIR` reads the baked models (and rigs) from `DIR` instead of the config's: the
//! main checkout's `assets/voxel-models` draws what is merged there, for a before | after.
//!
//! `--arm stamped` draws the animals in the world's voxels (`[figures] animals = "stamped"`),
//! the class path's grid pose, for reference.
//!
//! `--states` (RIG-STATES, `design/handoffs/rig-states-2026-10-10.md`): two grown bodies on
//! the rest-states script (`STATES`): an idle bout, falling asleep, breathing and waking,
//! hunkering in from standing, holding and standing back up, then cropping and hunkering in
//! from the crop. `--stills S,S,…` writes only the frames at those seconds
//! (`still-<s>.png`), every tick still staged.
//! `--asleep`: two grown animals standing, asleep and breathing, then awake; bellwing
//! is grounded. `--voxel-m 0.25` shows the coarse bin (default 0.125).
//!
//! `--idle` (RIG-STATES rounds 4 and 5): two grown loftstriders and a newborn calf (or two
//! grown frondgrazers) standing through one idle bout (`IDLE_LENGTH_S`, or `--length S`;
//! they idle after `idle::HOLD_S`). `--one`: a single grown loftstrider, closer (for one
//! action at a time, with `--figures-toml`).
//! `--handover`: the three loftstriders idling, then cropping, idling, walking a few steps,
//! idling, asleep and awake again (`HANDOVER`, or `--script T:STATE,...` with the states
//! `rest`, `crop`, `walk` and `sleep`), so each hand-over to and from idle shows.
//! `--figures-toml FILE` reads the `[figures]` table (as `FigureConfig`) from FILE: round 5
//! sets the idle actions' knobs (`[idle.loftstrider]`) there.
//!
//! ```text
//! cargo run -p cubarium --release --example voxel_feed_capture -- OUT_DIR --arm b \
//!     [--px N] [--heading DEG] [--flipbook PATH]
//!     [--founder frondgrazer|chorister|loftstrider|seedporter|lanternjaw|bellwing|capgnawer|
//!                littershredder|ripple-snail] [--pose stand|ground]
//!     [--aim] [--models DIR] [--states|--asleep|--idle|--handover] [--voxel-m N]
//!     [--stills S,S,...]
//! cargo run -p cubarium --release --example voxel_feed_capture -- OUT_DIR --perf N [--arm b]
//! ```
//!
//! Writes `OUT_DIR/frames/f-0000.png …` at 60 frames a second of world time. The heading is
//! degrees from +z toward +x (90: side-on, facing right). Both bodies crop on the same
//! script — a long bout, a pause, a short one, rest — and keep their own clip phases. The
//! state is forced on a copy of the view (`State::Cropping`); nothing is simulated. No
//! window is opened.
//!
//! `--perf N`: N grown frondgrazers all cropping in a wider world, no PNGs; prints the
//! frame's milliseconds (the clock's host work, and the render with its read-back) for the
//! arm and for the rig turned off, over the same frames.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};

use cubarium::sink::gpu::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::figure::RigDraw;
use cubarium::voxel::model::{ModelCell, ModelLibrary, Tag, palette_index};
use cubarium::voxel::project::Projection;
use cubarium::voxel::rig;
use cubarium::voxel::{Lighting, OrganismLook, VoxelConfig};
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_fauna::{
    Animal, Command as FaunaCommand, Fauna, FaunaConfig, FaunaView, Founder, MobilityMode,
    StartingStores, State,
};
use cubarium_voxel_flora::{Flora, FloraConfig};

/// The cropping script, in seconds from the start: `(from, to)` spans the bodies crop.
const BOUTS: [(f64, f64); 2] = [(0.5, 4.5), (5.3, 6.0)];
/// The bellwing's hover: its base this far over the floor, metres.
const BW_HOVER_M: f64 = 0.5;
/// The seedporter's perch: a rock post this many voxels above the floor under each body.
const SP_POST: u32 = 4;
/// Seconds the capture runs.
const LENGTH_S: f64 = 7.5;
/// The loftstrider's script: two loops of its 2.6 s feeding clip, a short bout, then asleep
/// (standing → lowered → standing).
const LS_BOUTS: [(f64, f64); 2] = [(0.5, 6.0), (7.0, 8.0)];
const LS_SLEEP: (f64, f64) = (9.0, 12.5);
const LS_LENGTH_S: f64 = 14.5;
/// The aiming script (`--aim`): from each time (seconds) the body's last bite is the cell
/// this far ahead of it, to its side (the body's model +z: right when it faces the
/// viewer side-on) and above its feet, metres. It crops from 0.5 s to the end.
const AIM_BITES: [(f64, f64, f64, f64); 4] = [
    (0.0, 0.75, 0.0, 0.9),
    (3.6, 0.75, 0.0, 3.4),
    (6.7, 0.0, -1.0, 2.2),
    (9.8, 0.0, 1.0, 2.2),
];
const AIM_LENGTH_S: f64 = 13.0;
/// The rest-states script (`--states`): from each time (seconds) the bodies' state, and
/// whether they are hunkered (`Animal::hunkered`, its state `Resting`). Standing still,
/// a resting body idles after `idle::HOLD_S`.
const STATES: [(f64, State, bool); 8] = [
    (0.0, State::Resting, false),
    (9.0, State::Asleep, false),
    (16.0, State::Resting, false),
    (17.5, State::Resting, true),
    (21.0, State::Resting, false),
    (23.0, State::Cropping, false),
    (26.0, State::Resting, true),
    (29.0, State::Resting, false),
];
const STATES_LENGTH_S: f64 = 31.0;
const ASLEEP_BOUT: (f64, f64) = (2.0, 8.0);
/// The idle bout (`--idle`), seconds, unless `--length` says.
const IDLE_LENGTH_S: f64 = 33.0;
/// The hand-over script (`--handover`): from each time (seconds) the bodies' state. A
/// `Walking` body steps forward at `WALK_MPS`; a still `Resting` one idles after the hold.
const HANDOVER: [(f64, State); 7] = [
    (0.0, State::Resting),
    (6.0, State::Cropping),
    (10.0, State::Resting),
    (15.0, State::Walking),
    (16.5, State::Resting),
    (21.0, State::Asleep),
    (26.0, State::Resting),
];
const HANDOVER_LENGTH_S: f64 = 31.0;
const WALK_MPS: f64 = 0.5;
const ASLEEP_LENGTH_S: f64 = 11.0;
const VOXEL_M: f64 = 0.125;
const HZ: f64 = cubarium_voxel::TICK_HZ as f64;

fn world(width: u32, depth: u32) -> World {
    world_of(width, 8, depth)
}

fn world_of(width: u32, height: u32, depth: u32) -> World {
    world_of_at(width, height, depth, VOXEL_M)
}

fn world_of_at(width: u32, height: u32, depth: u32, voxel_m: f64) -> World {
    let cfg = Config {
        width,
        height,
        depth,
        voxel_m,
        ..Config::default()
    };
    let mut w = World::empty(cfg.clone());
    for z in 0..cfg.depth {
        for x in 0..i64::from(cfg.width) {
            for y in 0..2 {
                let material = if y == 0 {
                    Material::Bedrock
                } else {
                    Material::Soil
                };
                w.apply(VoxelCommand::SetMaterial { x, y, z, material });
            }
        }
    }
    w
}

fn eating(tick: u64) -> bool {
    let t = tick as f64 / HZ;
    BOUTS.iter().any(|&(from, to)| t >= from && t < to)
}

/// The script's state at `tick`: the loftstrider's (`ls`) or the others'.
fn state_at(tick: u64, ls: bool) -> State {
    let t = tick as f64 / HZ;
    if !ls {
        return if eating(tick) {
            State::Cropping
        } else {
            State::Resting
        };
    }
    if LS_BOUTS.iter().any(|&(from, to)| t >= from && t < to) {
        State::Cropping
    } else if t >= LS_SLEEP.0 && t < LS_SLEEP.1 {
        State::Asleep
    } else {
        State::Resting
    }
}

/// The flipbook (`feed_flipbook.py`'s JSON): distinct frames, and per weight step `k` and
/// clip frame `j` the frame drawn.
struct Flipbook {
    frames: Vec<Arc<Vec<ModelCell>>>,
    grid: Vec<Vec<usize>>,
    fps: f64,
    levels: usize,
}

impl Flipbook {
    fn load(path: &std::path::Path) -> Result<Flipbook> {
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        let num = |k: &str| v[k].as_f64().with_context(|| format!("flipbook {k}"));
        let frames = v["frames"]
            .as_array()
            .context("flipbook frames")?
            .iter()
            .map(|f| {
                let cells = f.as_array().context("a frame")?.iter().map(|c| {
                    let c = c.as_array().context("a cell")?;
                    let i = |k: usize| c[k].as_i64().context("an offset").map(|v| v as i32);
                    let name = c[3].as_str().context("a material")?;
                    Ok(ModelCell {
                        offset: [i(0)?, i(1)?, i(2)?],
                        material: palette_index(name)
                            .with_context(|| format!("material {name}"))?,
                        tag: Tag::from_byte(c[4].as_u64().context("a tag")? as u8)
                            .context("a tag")?,
                    })
                });
                Ok(Arc::new(cells.collect::<Result<Vec<_>>>()?))
            })
            .collect::<Result<Vec<_>>>()?;
        let grid = v["grid"]
            .as_array()
            .context("flipbook grid")?
            .iter()
            .map(|row| {
                row.as_array().map(|r| {
                    r.iter()
                        .filter_map(|x| x.as_u64().map(|x| x as usize))
                        .collect()
                })
            })
            .collect::<Option<Vec<Vec<usize>>>>()
            .context("flipbook grid rows")?;
        Ok(Flipbook {
            frames,
            grid,
            fps: num("fps")?,
            levels: num("levels")? as usize,
        })
    }

    /// The frame drawn at clip weight `w` (linear, before the ease) and `phase_s` into the
    /// loop: the weight's nearest step, the loop's sampled frame at or before the phase.
    fn at(&self, w: f64, phase_s: f64) -> &Arc<Vec<ModelCell>> {
        let k = ((w * self.levels as f64).round() as usize).min(self.levels);
        let row = &self.grid[k];
        let j = ((phase_s * self.fps).floor() as i64).rem_euclid(row.len() as i64) as usize;
        &self.frames[row[j]]
    }
}

/// Each tick's clip weight and rate as `Animals::feed_weight` keeps them, for the bout
/// script: what the renderer extrapolates on the frame clock.
fn weights(last: u64) -> Vec<Option<(f64, f64)>> {
    let dt = 1.0 / HZ;
    let r = dt / rig::FEED_EASE_S;
    let mut out = vec![None; last as usize + 2];
    let mut entry: Option<(f32, bool)> = None;
    for tick in 1..=last + 1 {
        let feeding = eating(tick);
        let w = entry.map_or(0.0, |(w, was)| rig::advance_weight(w, was, dt));
        entry = (w > 0.0 || feeding).then_some((w, feeding));
        out[tick as usize] = entry.map(|(w, f)| {
            let w = f64::from(w);
            let rate = if f && w < 1.0 {
                r
            } else if !f && w > 0.0 {
                -r
            } else {
                0.0
            };
            (w, rate)
        });
    }
    out
}

/// The linear clip weight drawn at `td` ticks (the track draws one tick behind the clock):
/// the older tick's entry run on, else the newer's.
fn weight_at(ws: &[Option<(f64, f64)>], td: f64) -> f64 {
    let n = td.floor().max(0.0) as usize;
    match (
        ws.get(n).copied().flatten(),
        ws.get(n + 1).copied().flatten(),
    ) {
        (Some((w, r)), _) => (w + r * (td - n as f64)).clamp(0.0, 1.0),
        (None, Some((w, _))) => w,
        _ => 0.0,
    }
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let mut out = None;
    let mut px = 6u32;
    let mut heading_deg = 90.0f64;
    let mut arm = "b".to_string();
    let mut flip_path = None;
    let mut perf = None;
    let mut founder = Founder::Browser;
    let mut mode = MobilityMode::Ground;
    let mut aiming = false;
    let mut models_dir = None;
    let mut states = false;
    let mut asleep_only = false;
    let mut idle_bout = false;
    let mut handover = false;
    let mut one = false;
    let mut length: Option<f64> = None;
    let mut script: Option<Vec<(f64, State)>> = None;
    let mut figures_toml: Option<PathBuf> = None;
    let mut voxel_m = VOXEL_M;
    let mut pose_set = false;
    let mut stills: Option<Vec<f64>> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--px" => px = args.next().context("--px N")?.parse()?,
            "--heading" => heading_deg = args.next().context("--heading DEG")?.parse()?,
            "--arm" => arm = args.next().context("--arm a|b")?,
            "--flipbook" => {
                flip_path = Some(PathBuf::from(args.next().context("--flipbook PATH")?))
            }
            "--perf" => perf = Some(args.next().context("--perf N")?.parse::<usize>()?),
            "--aim" => aiming = true,
            "--states" => states = true,
            "--asleep" => asleep_only = true,
            "--idle" => idle_bout = true,
            "--handover" => handover = true,
            "--one" => one = true,
            "--length" => length = Some(args.next().context("--length S")?.parse()?),
            "--figures-toml" => figures_toml = Some(PathBuf::from(args.next().context("--figures-toml FILE")?)),
            "--script" => {
                handover = true;
                script = Some(
                    args.next()
                        .context("--script T:STATE,...")?
                        .split(',')
                        .map(|v| {
                            let (t, st) = v.split_once(':').context("T:STATE")?;
                            let st = match st {
                                "rest" => State::Resting,
                                "crop" => State::Cropping,
                                "walk" => State::Walking,
                                "sleep" => State::Asleep,
                                s => bail!("a state rest, crop, walk or sleep, not {s}"),
                            };
                            Ok((t.parse::<f64>()?, st))
                        })
                        .collect::<Result<_>>()?,
                )
            }
            "--voxel-m" => voxel_m = args.next().context("--voxel-m N")?.parse()?,
            "--stills" => {
                stills = Some(
                    args.next()
                        .context("--stills S,S,...")?
                        .split(',')
                        .map(|v| v.parse::<f64>().context("a still's seconds"))
                        .collect::<Result<_>>()?,
                )
            }
            "--models" => models_dir = Some(PathBuf::from(args.next().context("--models DIR")?)),
            "--founder" => {
                founder = match args.next().context("--founder NAME")?.as_str() {
                    "frondgrazer" | "browser" => Founder::Browser,
                    "chorister" | "veilhound" => Founder::Chorister,
                    "loftstrider" => Founder::Loftstrider,
                    "lanternjaw" => Founder::Lanternjaw,
                    "capgnawer" => Founder::Capgnawer,
                    "littershredder" => Founder::Blind,
                    "ripple-snail" => Founder::RippleSnail,
                    "bellwing" => {
                        mode = MobilityMode::Fly;
                        Founder::Bellwing
                    }
                    "seedporter" => {
                        if mode == MobilityMode::Ground {
                            mode = MobilityMode::Perched;
                        }
                        Founder::Seedporter
                    }
                    f => bail!(
                        "--founder frondgrazer, chorister, loftstrider, seedporter, lanternjaw, bellwing, capgnawer, littershredder or ripple-snail, not {f}"
                    ),
                }
            }
            "--pose" => {
                pose_set = true;
                mode = match args.next().context("--pose stand|ground")?.as_str() {
                    "stand" => MobilityMode::Perched,
                    "ground" => MobilityMode::Ground,
                    p => bail!("--pose stand or ground, not {p}"),
                }
            }
            _ if out.is_none() => out = Some(PathBuf::from(a)),
            _ => bail!("unexpected argument {a}"),
        }
    }
    anyhow::ensure!(
        [states, asleep_only, idle_bout, handover].iter().filter(|&&x| x).count() <= 1,
        "choose one of --states, --asleep, --idle or --handover"
    );
    if asleep_only && founder == Founder::Bellwing && !pose_set {
        mode = MobilityMode::Ground;
    }
    let rig_draw = match arm.as_str() {
        "a" | "stamped" => RigDraw::Off,
        "b" => RigDraw::Turn,
        a => bail!("--arm a, b or stamped, not {a}"),
    };
    let flip = match (&*arm, &flip_path) {
        ("a", Some(p)) => Some(Flipbook::load(p)?),
        // today's drawing: the rig off, no flipbook
        ("a", None) => None,
        _ => None,
    };
    if let Some(n) = perf {
        return run_perf(n, px, rig_draw, founder);
    }
    let out =
        out.context("usage: voxel_feed_capture OUT_DIR --arm a|b [--px N] [--heading DEG]")?;
    let frames = out.join("frames");
    std::fs::create_dir_all(&frames)?;

    // the Veilhound is 2.2 m with its tail, 18 voxels: a wider and deeper floor; the
    // loftstrider 3.4 m tall and 2.4 m across its fronds, reaching further: taller still
    let ls = founder == Founder::Loftstrider;
    let sp = founder == Founder::Seedporter;
    let lj = founder == Founder::Lanternjaw;
    let bw = founder == Founder::Bellwing;
    let small = matches!(
        founder,
        Founder::Capgnawer | Founder::Blind | Founder::RippleSnail
    );
    let perched = sp && mode == MobilityMode::Perched;
    anyhow::ensure!(!aiming || ls, "--aim is the loftstrider's");
    let idling = idle_bout || handover;
    anyhow::ensure!(!handover || ls, "--handover is the loftstrider's");
    anyhow::ensure!(!idle_bout || ls || founder == Founder::Browser, "--idle is the loftstrider's and the frondgrazer's");
    anyhow::ensure!(!one || (ls && idle_bout), "--one is the loftstrider's, with --idle");
    let script = script.unwrap_or_else(|| HANDOVER.to_vec());
    let world_of = |width, height, depth| world_of_at(width, height, depth, voxel_m);
    let world = |width, depth| world_of(width, 8, depth);
    let (mut w, xs, z) = match founder {
        Founder::Chorister => (world(48, 16), vec![15, 36], 8),
        Founder::Loftstrider if aiming => (world_of(52, 36, 20), vec![26], 10),
        // one grown loftstrider, close
        Founder::Loftstrider if one => (world_of(34, 34, 20), vec![17], 10),
        // two adults and the calf, room to walk a few steps
        Founder::Loftstrider if idling => (world_of(74, 36, 20), vec![12, 33, 54], 10),
        Founder::Loftstrider => (world_of(52, 36, 20), vec![16, 38], 10),
        // the ground pose is 1.14 m long with its tail; the perched one 1.04 m tall
        Founder::Seedporter => (world_of(26, 14, 9), vec![8, 18], 4),
        // 1.0 m from the blades to the tail root, the lures arching to 0.6 m
        Founder::Lanternjaw => (world_of(26, 10, 9), vec![8, 18], 4),
        // 0.375 m across the wings, 0.4 m tall with the tendril, hovering
        Founder::Bellwing => (world_of(14, 10, 7), vec![4, 10], 3),
        // 0.19-0.375 m long: two or three voxels each
        Founder::Capgnawer | Founder::Blind | Founder::RippleSnail => {
            (world_of(12, 6, 5), vec![3, 8], 2)
        }
        // the rest-states script turns the grown body three-quarter: a deeper floor
        _ if states => (world(22, 9), vec![6, 15], 4),
        _ => (world(22, 7), vec![6, 15], 3),
    };
    if perched {
        for &x in &xs {
            for y in 2..2 + SP_POST {
                w.apply(VoxelCommand::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Rock,
                });
            }
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    for x in xs {
        anyhow::ensure!(
            fauna.apply(
                &w,
                FaunaCommand::IntroduceFounder {
                    x,
                    z,
                    founder,
                    stores: StartingStores::FULL,
                    heading_rad: heading_deg.to_radians(),
                }
            ),
            "could not place a {} at x {x}",
            founder.name()
        );
    }
    let flora = Flora::new(FloraConfig::default());
    let fv = fauna.view();
    let core = &fv.config.founder(founder).core;
    let (adult, newborn) = (core.body_max, core.body_min);
    let mut animals = fv.animals.to_vec();
    for (i, a) in animals.iter_mut().enumerate() {
        // the loftstrider's second is a newborn calf (its own build, its own bin); the
        // seedporter's a newborn (its pose models are one bin: the adult's); the
        // lanternjaw's a newborn, the founder's smallest bin (its larva is the rider)
        a.body = if idling && ls {
            if i == 2 { newborn } else { adult }
        } else if !states && !asleep_only && (ls || sp || lj || bw || small) && i == 1 {
            newborn
        } else {
            adult
        };
        a.state = State::Resting;
        if bw && mode == MobilityMode::Fly {
            // aloft, holding still: as it sips at a flower
            a.mobility.mode = MobilityMode::Fly;
            a.mobility.climb = None;
            a.mobility.perch = None;
            a.pose.y_m = 2.0 * voxel_m + BW_HOVER_M;
        } else if bw {
            a.mobility.mode = mode;
            a.mobility.climb = None;
            a.mobility.perch = None;
        }
        if sp {
            a.mobility.mode = mode;
            a.mobility.climb = None;
            a.mobility.perch = None;
            if perched {
                // on the post's top
                a.site.y = 1 + SP_POST;
                a.pose.y_m = f64::from(2 + SP_POST) * voxel_m;
            }
        }
    }

    let world_cfg = w.config().clone();
    let mut cfg = VoxelConfig {
        sim: cubarium_session::SimParams {
            world: world_cfg.clone(),
            ..Default::default()
        },
        raster_height: 0,
        px_per_voxel: px,
        lighting: Lighting::Lit,
        organisms: OrganismLook::Models,
        ..VoxelConfig::default()
    };
    cfg.figures.rig = rig_draw;
    if arm == "stamped" {
        // the stamped world's animals (before H2's model pass), as the grid poses them
        cfg.figures.animals = cubarium::voxel::figure::AnimalDraw::Stamped;
    }
    if let Some(dir) = models_dir {
        cfg.models_dir = dir;
    }
    if let Some(p) = &figures_toml {
        let rig = cfg.figures.rig;
        cfg.figures = toml::from_str(&std::fs::read_to_string(p)?).with_context(|| format!("{}", p.display()))?;
        cfg.figures.rig = rig;
    }
    for a in &animals {
        println!("animal {} body {:.3}", a.id, a.body);
    }
    if flip.is_some() {
        // the flipbook swaps its model outright, as a flipbook does
        cfg.figures.swap_s = 0.0;
    }
    let models =
        Arc::new(ModelLibrary::load(&cfg.models_dir, voxel_m).context("the baked models")?);
    let loop_s = {
        let (r, _) = models
            .rig_in_mode(founder, mode)
            .with_context(|| format!("the {} has no rig in {mode:?}: rebake it", founder.name()))?;
        r.loop_s(r.clip("cropping").context("the rig has no feeding clip")?)
    };
    let proj = Projection::new(cfg.tilt_degrees, px, 0, &world_cfg)?;
    let (rw, rh) = (u32::from(proj.raster_w), u32::from(proj.raster_h));
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions {
            models: Some(models.clone()),
            ..Default::default()
        },
    )?;

    let length_s = match (ls, aiming) {
        _ if states => STATES_LENGTH_S,
        _ if length.is_some() => length.unwrap_or_default(),
        _ if idle_bout => IDLE_LENGTH_S,
        _ if handover => HANDOVER_LENGTH_S,
        _ if asleep_only => ASLEEP_LENGTH_S,
        (true, true) => AIM_LENGTH_S,
        (true, false) => LS_LENGTH_S,
        _ => LENGTH_S,
    };
    // the frames `--stills` asks for, by frame number (60 a second)
    let still_frames: Option<Vec<(u32, f64)>> = stills.as_ref().map(|s| {
        s.iter()
            .map(|&t| (((t * 60.0).round() as u32).saturating_sub(3), t))
            .collect()
    });
    let last = (length_s * HZ).round() as u64;
    let ws = weights(last);
    let mut frame = 0u32;
    let mut shown: Vec<Option<*const Vec<ModelCell>>> = vec![None; animals.len()];
    for tick in 1..=last {
        for a in &mut animals {
            a.state = state_at(tick, ls);
            if asleep_only {
                let t = tick as f64 / HZ;
                a.state = if t >= ASLEEP_BOUT.0 && t < ASLEEP_BOUT.1 {
                    State::Asleep
                } else {
                    State::Resting
                };
            }
            if states {
                let t = tick as f64 / HZ;
                let &(_, state, hunkered) =
                    STATES.iter().rev().find(|s| t >= s.0).unwrap_or(&STATES[0]);
                a.state = state;
                a.hunkered = hunkered;
            }
            if idle_bout {
                a.state = State::Resting;
            }
            if handover {
                let t = tick as f64 / HZ;
                let &(_, state) = script.iter().rev().find(|s| t >= s.0).unwrap_or(&script[0]);
                a.state = state;
                if state == State::Walking {
                    // a step forward along its heading each tick
                    let (sh, ch) = a.pose.heading_rad.sin_cos();
                    a.pose.x += WALK_MPS / HZ * sh;
                    a.pose.z += WALK_MPS / HZ * ch;
                }
            }
            if aiming {
                let t = tick as f64 / HZ;
                a.state = if t >= 0.5 {
                    State::Cropping
                } else {
                    State::Resting
                };
                let &(_, ahead, side, up) = AIM_BITES
                    .iter()
                    .rev()
                    .find(|b| t >= b.0)
                    .unwrap_or(&AIM_BITES[0]);
                // the body's forward (sin h, cos h) and its model +z (−cos h, sin h)
                let (sh, ch) = a.pose.heading_rad.sin_cos();
                let x = a.pose.x + ahead * sh - side * ch;
                let z = a.pose.z + ahead * ch + side * sh;
                let y = f64::from(a.site.y) + 1.0 + up / voxel_m;
                a.bite = cubarium_voxel_fauna::LastBite(Some(cubarium_voxel_flora::Site {
                    x: (x / voxel_m).floor() as u32,
                    y: y.floor() as u32,
                    z: (z / voxel_m).floor() as u32,
                }));
            }
        }
        for k in 0..3 {
            let t = tick as f64 + f64::from(k) / 3.0;
            let mut restage = k == 0;
            if let Some(fb) = &flip {
                // the drawn time, one tick behind the clock
                let td = t - 1.0;
                for (i, a) in animals.iter().enumerate() {
                    let cells = fb.at(
                        weight_at(&ws, td),
                        td / HZ + rig::phase_offset_s(a.id, loop_s),
                    );
                    if shown[i] != Some(Arc::as_ptr(cells)) {
                        shown[i] = Some(Arc::as_ptr(cells));
                        sink.set_figure_cells(a.id, Some(cells.clone()));
                        restage = true;
                    }
                }
            }
            if restage {
                stage(&mut sink, &w, &flora, fv, &animals, tick)?;
            }
            let path = match &still_frames {
                None => Some(frames.join(format!("f-{frame:04}.png"))),
                Some(s) => s
                    .iter()
                    .find(|(f, _)| *f == frame)
                    .map(|(_, t)| out.join(format!("still-{t}.png"))),
            };
            frame += 1;
            let Some(path) = path else { continue };
            sink.set_clock(tick, f64::from(k) / 3.0);
            sink.render()?;
            let rgb: Vec<u8> = sink
                .read_raster()?
                .chunks_exact(4)
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect();
            write_png(&path, rw, rh, &rgb)?;
        }
    }
    println!(
        "{rw}x{rh}; {frame} frames at 60 a second in {}",
        frames.display()
    );
    Ok(())
}

fn stage(
    sink: &mut VoxelGpuSink,
    w: &World,
    flora: &Flora,
    fv: FaunaView<'_>,
    animals: &[Animal],
    tick: u64,
) -> Result<()> {
    let mut view = w.view();
    view.tick = tick;
    anyhow::ensure!(
        sink.stage_view(&view, flora.view(), FaunaView { animals, ..fv }),
        "no staging buffer"
    );
    Ok(())
}

/// `n` grown frondgrazers (or `founder`s) cropping: each frame's milliseconds with the rig
/// drawn and with it off, over the same 240 frames.
fn run_perf(n: usize, px: u32, rig_draw: RigDraw, founder: Founder) -> Result<()> {
    let (width, depth) = (160u32, 48u32);
    let w = world(width, depth);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut placed = 0;
    'rows: for z in (2..depth - 2).step_by(3) {
        for x in (4..width as i64 - 4).step_by(8) {
            if placed == n {
                break 'rows;
            }
            let heading_rad = (placed as f64 * 0.7).rem_euclid(std::f64::consts::TAU);
            if fauna.apply(
                &w,
                FaunaCommand::IntroduceFounder {
                    x,
                    z,
                    founder,
                    stores: StartingStores::FULL,
                    heading_rad,
                },
            ) {
                placed += 1;
            }
        }
    }
    anyhow::ensure!(placed == n, "placed {placed} of {n} {}s", founder.name());
    let flora = Flora::new(FloraConfig::default());
    let fv = fauna.view();
    let adult = fv.config.founder(founder).core.body_max;
    let mut animals = fv.animals.to_vec();
    for a in &mut animals {
        a.body = adult;
        a.state = State::Cropping;
    }
    let world_cfg = w.config().clone();
    let base = VoxelConfig {
        sim: cubarium_session::SimParams {
            world: world_cfg.clone(),
            ..Default::default()
        },
        raster_height: 0,
        px_per_voxel: px,
        lighting: Lighting::Lit,
        organisms: OrganismLook::Models,
        ..VoxelConfig::default()
    };
    let models = Arc::new(ModelLibrary::load(&base.models_dir, VOXEL_M)?);
    for draw in [rig_draw, RigDraw::Off] {
        let mut cfg = base.clone();
        cfg.figures.rig = draw;
        let proj = Projection::new(cfg.tilt_degrees, px, 0, &world_cfg)?;
        let mut sink = VoxelGpuSink::new(
            &cfg,
            proj,
            VoxelGpuSinkOptions {
                models: Some(models.clone()),
                ..Default::default()
            },
        )?;
        let (mut clock_ms, mut render_ms, mut frames) = (0.0, 0.0, 0);
        for tick in 1..=80u64 {
            stage(&mut sink, &w, &flora, fv, &animals, tick)?;
            for k in 0..3 {
                let t0 = Instant::now();
                sink.set_clock(tick, f64::from(k) / 3.0);
                let t1 = Instant::now();
                sink.render()?;
                let _ = sink.read_raster()?;
                let t2 = Instant::now();
                // the first second eases every body in; time the rest
                if tick > 20 {
                    clock_ms += (t1 - t0).as_secs_f64() * 1e3;
                    render_ms += (t2 - t1).as_secs_f64() * 1e3;
                    frames += 1;
                }
            }
        }
        let f = f64::from(frames);
        println!(
            "{n} cropping, rig {draw:?}: clock (host figures + bones) {:.3} ms, render + read-back {:.3} ms a frame, over {frames} frames; {}",
            clock_ms / f,
            render_ms / f,
            {
                let s = sink.figure_atlas_stats();
                format!(
                    "{} tiles, AA {}, dropped {}",
                    s.tiles, s.supersample, s.dropped
                )
            },
        );
    }
    Ok(())
}

fn write_png(path: &std::path::Path, w: u32, h: u32, rgb: &[u8]) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("{}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgb)?;
    Ok(())
}

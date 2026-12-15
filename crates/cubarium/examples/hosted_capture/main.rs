//! `hosted_capture` (RF-SWITCH 4c): **stills and motion of what the hosted app draws**, headless.
//! The real hosted path runs: a session runs the saved world, the hosted renderer's hook posts
//! it to the pack thread, the presenter adopts and flips each version, and the free camera
//! (the render core, `core_only` as the app's view sets it) draws the frames taken here. The
//! presenter draws offscreen and hands frames over by read-back: no window or surface is ever
//! made. It uses only the hosted API main had before RF-SWITCH ([`live`]), so a copy of this
//! directory builds against either side of a comparison.
//!
//! ```text
//! cargo run --release -p cubarium --features rtx --example hosted_capture -- \
//!     --gpu-target headless --gpu-capture OUT --save DIR [--config config/desktop/terrarium-wide.toml] \
//!     [--tick T] [--light save|day|night|midnight] [--night-sheet] [--cameras near,far,low,cave] [--camera-file F.json] \
//!     [--width 1280] [--height 720] [--settle 90] [--orbit SECONDS --orbit-camera near] \
//!     [--orbit-degrees 120] [--fps 30] [--events shower,plant,dig --event-camera near --event-seconds 10]
//! cargo run ... --example hosted_capture -- --scenes --save DIR
//! cargo run ... --example hosted_capture -- --found --size 128,128,128 --seed 1 --save-to DIR [--set PATH=VALUE]...
//! ```
//!
//! - **Cameras.** Named shots (`near`, `far`, `low`, `cave`) are framed from the saved world
//!   itself (`--scenes` prints them): `near` orthographic over the densest forest, `far`
//!   orthographic over the whole world, `low` a low perspective into the forest's crowns, `cave`
//!   a perspective into the most roofed glowcaps (the forest when there are none). `--camera-file` (a JSON map name -> shot,
//!   [`live::Shot`]) overrides or adds shots.
//! - **Paused tick.** The world installs paused at its saved tick; `--tick` steps it on to a
//!   later one; `--light day|night` sets the wall clock of a `local` day clock to noon or
//!   midnight, or steps a `cycle` clock on to its first tick with the sun 0.35 rad up (day) or
//!   0.1 rad down (night) (both sides of a comparison step the same ticks); `midnight` steps a
//!   `cycle` clock on to the tick of the next day nearest midnight (deep night).
//! - **Night previews** (`--night-sheet`, NIGHT-LIGHT): see [`night`].
//! - **Stills.** `--settle` seconds of frames first (the GPU world's load and sky bake), then
//!   per camera the settled picture: `OUT/<camera>/000000.png`.
//! - **Orbit.** `--orbit S`: an S-second orbit of `--orbit-degrees` round `--orbit-camera`, in
//!   real time, sampled at `--fps`: `OUT/orbit/%06d.png`.
//! - **Events.** `--events`: each an `--event-seconds` real-time clip from `--event-camera` with
//!   the world running: `shower` (a shower starts, speed 1), `plant` (speed 4, so a plant step
//!   lands; grow-in), `dig` (speed 1; a pit 8 x 6 x 8 under the camera's focus a second in):
//!   `OUT/<event>/%06d.png`; `run` (speed 1, nothing else: the live app's running world).
//!   The world pauses again after each.
//! - `OUT/capture.json`: the tick, size, shots, frame counts and the renderer's stats.
//! - `--scenes` prints the framing JSON (and the day clock) for a save, no GPU.
//!   Its `look` holds shots aimed at the GPU feed's plant look changes ([`look_scenes`]:
//!   `reflect`, `outline`, `submerged`, `shadow`, `glyph`; write `look.shots` to a
//!   `--camera-file`), and `look.low_sun`, a tick to pass as `--tick` for a low sun. `--found`
//!   founds a world (`--size`, torus, `--seed`, `--sim-config`) and saves it to `--save-to`.
#[path = "live.rs"]
mod live;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use cubarium_session::{Session, SessionOptions, WorldSpec};
use cubarium_voxel::World;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::{Flora, Species};
use live::{Live, Shot};
use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
mod vine_wall;
mod night;
mod year;
mod clouds_cost;
mod view_cost;
mod cloud_sheet;
mod light;
mod sensor;
use serde_json::json;

#[derive(Parser)]
#[command(about = "Headless stills and motion of the hosted app's picture")]
struct Args {
    #[arg(long, value_parser = ["headless"], default_value = "headless")]
    gpu_target: String,
    #[arg(long)]
    gpu_capture: Option<PathBuf>,
    #[arg(long, default_value = "config/desktop/terrarium-wide.toml")]
    config: PathBuf,
    #[arg(long)]
    save: Option<PathBuf>,
    #[arg(long)]
    tick: Option<u64>,
    #[arg(long, value_parser = ["save", "day", "night", "midnight"], default_value = "save")]
    light: String,
    #[arg(long, value_delimiter = ',', default_value = "near,far,low,cave")]
    cameras: Vec<String>,
    #[arg(long)]
    camera_file: Option<PathBuf>,
    #[arg(long, default_value_t = 1280)]
    width: u32,
    #[arg(long, default_value_t = 720)]
    height: u32,
    /// Seconds of frames before the first still (the GPU world's load and sky bake).
    #[arg(long, default_value_t = 90.0)]
    settle: f64,
    #[arg(long, default_value_t = 0.0)]
    orbit: f64,
    #[arg(long, default_value = "near")]
    orbit_camera: String,
    #[arg(long, default_value_t = 120.0)]
    orbit_degrees: f32,
    /// NEAREST-COPY: during the orbit the camera also tilts, evenly, from its shot's pitch to
    /// this one (degrees; with `--orbit-degrees 0` a tilt alone).
    #[arg(long)]
    orbit_pitch_to: Option<f32>,
    #[arg(long, default_value_t = 30)]
    fps: u32,
    #[arg(long, value_delimiter = ',')]
    events: Vec<String>,
    #[arg(long, default_value = "near")]
    event_camera: String,
    #[arg(long, default_value_t = 10.0)]
    event_seconds: f64,
    #[arg(long)]
    no_warm: bool,
    /// CAM: first the settled picture of the camera the world opens with (the app's own
    /// framing, free; nothing aimed): `OUT/start/000000.png`.
    #[arg(long)]
    start: bool,
    /// Enable fine models for these stills.
    #[arg(long)]
    fine: bool,
    /// Override the viewer's configured sun shadows (map or traced).
    #[arg(long)]
    sun_shadows: Option<cubarium_voxel::registry::SunShadows>,
    #[arg(long)]
    antialiasing: Option<cubarium_voxel::registry::Antialiasing>,
    /// PLANT-CAP: the Settings page's fine detail (`normal` or `fine`) over the config's.
    #[arg(long, value_parser = ["normal", "fine"])]
    fine_detail: Option<String>,
    #[arg(long, value_parser = ["100", "67", "50"])]
    render_scale: Option<String>,
    /// Wait for the visible vine bricks and record their actual submitted work.
    #[arg(long, value_parser = ["on","off"])]
    vine_fine: Option<String>,
    /// Capture the single-sample path with the configured temporal resolve.
    #[arg(long)]
    taa: bool,
    /// Record the wall at rest while enabling detail from an empty cache (seconds).
    #[arg(long, default_value_t = 0.)]
    vine_fill: f64,
    /// Start a shower and advance the save before freezing the still pair.
    #[arg(long)]
    shower_still: bool,
    #[arg(long)]
    indexed_plant_quads: bool,
    /// COVER-WIRE: after each camera's still, this many frames drawn again at it (the pass's
    /// models and instances as the app last set them, the fine clock stepping at 60 a second):
    /// their median GPU ms (the core and sky passes) and the fine pass's counts, in
    /// `OUT/<camera>-gpu.json`.
    #[arg(long, default_value_t = 0)]
    measure_frames: u32,
    /// COVER-FAULTS: during the orbit clip, also move the focus by this many voxels along x
    /// and z (a slow pan across the ground), `DX,DZ`.
    #[arg(long, value_delimiter = ',')]
    pan: Vec<f32>,
    /// Advance the world during the orbit.
    #[arg(long)]
    orbit_live: bool,
    /// Compare the standard body-cube sun with the software reference or the per-cube trial.
    #[arg(long, value_enum)]
    figure_sun: Option<live::FigureSunArg>,
    /// RESOLVE-LEVELS: after the cameras, each sampling arm in turn on each camera (`four`,
    /// `s100`, `s67`, `s50`; AA-SETTINGS: `f67`, `f50` four samples and `off`, `o67`, `o50`
    /// antialiasing off at that render scale; `s67r`, `s50r`: Smooth with fine levels picked by the render
    /// target's pixels, the pick before RESOLVE-LEVELS): the settled still
    /// `OUT/<camera>-<arm>/000000.png`, and with `--fine` each fine instance's pick on stderr
    /// (`pick ...` lines).
    #[arg(long, value_delimiter = ',')]
    sampling: Vec<String>,
    /// HORIZON: after the cameras, each land's end in turn (`today`, `haze`, `curve`,
    /// `curve-deep`, `curve-haze`): the app's opening camera (the one `--start` pictured,
    /// needed) as `OUT/start-<end>/`, it tilted to level as `OUT/level-<end>/` and up to
    /// `--horizon-tilt` as `OUT/tilt-<end>/`.
    #[arg(long, value_delimiter = ',')]
    horizons: Vec<String>,
    /// HORIZON: per land's end, also the tilted view at night (`OUT/night-<end>/`): the save's
    /// world as it is, drawn under the night sky the capture's `--light night` would reach
    /// (the sky's day phase set for the picture, `capture_day`; no tick is run).
    #[arg(long)]
    horizon_night: bool,
    #[arg(long, default_value_t = -10.0, allow_hyphen_values = true)]
    horizon_tilt: f32,
    /// HORIZON: the opening camera zoomed out to this eye distance (voxels), `OUT/far-<end>/`
    /// (0: none).
    #[arg(long, default_value_t = 0.0)]
    horizon_far: f32,
    /// HORIZON: per land's end in `--horizons`, a real-time clip of this many seconds: from the
    /// opening camera the view tilts up to `--horizon-tilt` over the first half, then pans
    /// ahead `--horizon-pan` voxels: `OUT/move-<end>/%06d.png`.
    #[arg(long, default_value_t = 0.0)]
    horizon_move: f64,
    #[arg(long, default_value_t = 300.0)]
    horizon_pan: f32,
    /// CLOUDS: after the cameras, each cloud look in turn (`sky`, `blocky`, `decks`,
    /// each with `@cells` or `@smooth` for its shadows' source; the app's defaults otherwise),
    /// from the app's opening camera (`--start`, needed), the weather held at a preset, the
    /// view the app's default (CLOUDS-R2: under): `OUT/<row>-<look>[-<source>]/` for rows
    /// patchy-start, patchy-tilt, overcast-tilt, storm-tilt (tilted to `--clouds-tilt`),
    /// with `--clouds-night` night-patchy-tilt, and patchy-limit (zoomed out to the furthest
    /// the camera allows under the clouds, or `--clouds-far` where nothing stops it).
    #[arg(long, value_delimiter = ',')]
    clouds: Vec<String>,
    #[arg(long, default_value_t = 600.0)]
    clouds_far: f32,
    #[arg(long, default_value_t = -10.0, allow_hyphen_values = true)]
    clouds_tilt: f32,
    #[arg(long)]
    clouds_night: bool,
    /// CLOUDS: per look in `--clouds-film` (as `--clouds`), a real-time clip of this many
    /// seconds under patchy cover: from the opening view it pans ahead `--horizon-pan` voxels
    /// (the first third), zooms out to the furthest the camera allows (`--clouds-far` where
    /// nothing stops it; the second), then tilts up to `--clouds-tilt` (the last):
    /// `OUT/move-<look>[-<source>]/%06d.png`.
    #[arg(long, default_value_t = 0.0)]
    clouds_move: f64,
    #[arg(long, value_delimiter = ',', default_value = "sky,blocky")]
    clouds_film: Vec<String>,
    #[arg(long)]
    scenes: bool,
    /// PLANT-CAP: print each stand of this species (its site, and the columns within 6 holding
    /// standing water), then exit; no GPU. For framing a camera on a stand by the water.
    #[arg(long)]
    stand_sites: Option<String>,
    /// NEAREST-COPY: load the save's terrain and plants with no animals (an empty animal
    /// layer): a save whose animals' schema this build refuses still shows its land and plants.
    #[arg(long)]
    no_fauna: bool,
    /// SAVE-REFOUND: a save whose animals this build cannot read loads anyway, its animals
    /// re-founded on a fresh layer of the default animal config (the report on stderr).
    /// Without it such a save is refused, as before.
    #[arg(long)]
    refound: bool,
    /// NIGHT-LIGHT: after the cameras, the night previews ([`night`]): four views at 45
    /// degrees, each at every level of the night's sky light, `OUT/frames/<view>-<level>.png`.
    /// Pair it with `--light midnight` (deep night); `--cameras far` keeps the named
    /// cameras' pass short.
    #[arg(long)]
    night_sheet: bool,
    /// `--night-sheet`: only these views (`opening`, `far`, `dark`, `animals`); all by default.
    #[arg(long, value_delimiter = ',')]
    night_views: Vec<String>,
    /// `--night-sheet`: seconds each still waits after its light is set.
    #[arg(long, default_value_t = 1.5)]
    night_wait: f64,
    #[arg(long)]
    found: bool,
    #[arg(long, value_delimiter = ',', default_value = "128,96,128")]
    size: Vec<u32>,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long, default_value = "config/desktop/terrarium.toml")]
    sim_config: PathBuf,
    /// `--found`: `torus` (the default) or `ring` (the strip, as a desktop terrarium is).
    #[arg(long, value_parser = ["torus", "ring"], default_value = "torus")]
    topology: String,
    #[arg(long)]
    save_to: Option<PathBuf>,
    /// `--found`: registry `PATH=VALUE` overrides, as `cubarium voxel --set` takes them.
    #[arg(long = "set")]
    sets: Vec<String>,
    /// ROCK-LOOK: after the cameras, each of these rock looks in turn, as
    /// `LOOK[+STRATA][@CAP]` (`[render] rock_look` names: today, lift, lift-more, pale-cap,
    /// slate, rose, grain, strata, cap-grain; `rock_strata` names: seams, bands, veins; CAP
    /// the `[render.rock] cap` amount, the config's other amounts kept): every camera's
    /// settled still in `OUT/<camera>-rock-<label>/000000.png` (the label the spec with `+`
    /// and `@` as `-`), and with `--orbit` the orbit in `OUT/orbit-rock-<label>/` (in place of
    /// the plain orbit).
    #[arg(long, value_delimiter = ',')]
    rock_looks: Vec<String>,
    /// YEAR-SUN: stills of the year's seasons from the opening camera (needs `--start`): see
    /// [`year`]. `--year-number` picks the year, `--year-low-deg` how high (drawn, degrees) the
    /// sun stands in the distance and extremes stills.
    #[arg(long)]
    year: bool,
    #[arg(long, default_value_t = 1, allow_hyphen_values = true)]
    year_number: i64,
    #[arg(long, default_value_t = 12.0)]
    year_low_deg: f32,
    /// YEAR-SUN: a clip of one year in this many seconds at the fixed hour `--year-hour` (24-hour
    /// dial), tilted toward the sun (0: none).
    #[arg(long, default_value_t = 0.0)]
    year_film: f64,
    #[arg(long, default_value_t = 19.25)]
    year_hour: f32,
    /// DUSK-SHADOWS: stills of the sun setting from the opening camera at 45 degrees (needs
    /// `--start`), one per `--dusk-deg` (the simulation's sun height, degrees): see
    /// [`year::dusk`].
    #[arg(long)]
    dusk: bool,
    #[arg(long, value_delimiter = ',', allow_hyphen_values = true, default_value = "24,16,12,9,6,4,2,0,-3,-8")]
    dusk_deg: Vec<f32>,
    /// DUSK-SHADOWS: each `--dusk` still again from the opening camera zoomed out this many
    /// times (0: none).
    #[arg(long, default_value_t = 4.0)]
    dusk_wide: f32,
    /// REAL-LIGHT: today's lean light and the real light side by side at midsummer and
    /// midwinter noon, dusk and night ([`light::sheet`]; needs `--start`).
    #[arg(long)]
    light_sheet: bool,
    /// REAL-LIGHT: each `--light-sheet` still again zoomed out this many times (0: none).
    #[arg(long, default_value_t = 3.0)]
    light_wide: f32,
    /// REAL-LIGHT: the close-up's zoom, times the opening camera's (under 1: closer).
    #[arg(long, default_value_t = 0.35)]
    light_close: f32,
    /// REAL-LIGHT: the dusk still's drawn sun height, degrees.
    #[arg(long, default_value_t = 5.0)]
    light_dusk_deg: f32,
    /// REAL-LIGHT: lean, real and lean again timed at the first `--cost-sizes` ([`light::cost`]).
    #[arg(long)]
    light_cost: bool,
    /// SENSOR: stills of the drone's sensor view round these animals (fauna ids; [`sensor`]).
    #[arg(long, value_delimiter = ',')]
    sensor_animals: Vec<u64>,
    /// SENSOR stage 2: try only these yaws (degrees) for the sensor stills (the earlier stills'
    /// kept yaw, for the same camera).
    #[arg(long, value_delimiter = ',')]
    sensor_yaws: Vec<f32>,
    /// SENSOR stage 2: for these animals, a 3-second real-time clip of the camera sliding
    /// sideways past each with the sensor on, under Smooth (`<name>-<id>-stage2-pan.mp4`).
    #[arg(long, value_delimiter = ',')]
    sensor_pan: Vec<u64>,
    /// SENSOR stage 2's timing: of these animals' kept cameras, the one where the sensor's
    /// interim rule (the animal, then the others within 20 m, nearest first, 16 in all) finds the
    /// most hidden, timed sensor off, on, off (`--cost-warm`, `--cost-frames`), under the run's
    /// antialiasing, at the run's size (`sensor/sensor-cost.json`).
    #[arg(long, value_delimiter = ',')]
    sensor_cost: Vec<u64>,
    /// SENSOR-TRIM: pictures for "which animals get a patch": one camera round one of these
    /// animals drawn as each option would choose ([`sensor::which`]; `sensor/which.json`).
    #[arg(long, value_delimiter = ',')]
    sensor_which: Vec<u64>,
    /// SENSOR-LOOKS (look question 5): with `--sensor-animals`, each still also in the cyber
    /// palette and the player's one colour (`<name>-<id>-palette-{cyber,player}.png`).
    #[arg(long)]
    sensor_palettes: bool,
    /// SENSOR-LOOKS (look question 3): for these animals, the yaw at which terrain hides each
    /// most, drawn with `[sensor] through_ground` off and on (`<name>-<id>-ground-{off,on}.png`,
    /// `sensor/ground.json`; [`sensor::ground`]).
    #[arg(long, value_delimiter = ',')]
    sensor_ground: Vec<u64>,
    /// CLOUDS-COST: the cloud looks' GPU cost per view ([`clouds_cost`]; needs `--start`).
    #[arg(long)]
    clouds_cost: bool,
    /// CLOUDS-COST: the sizes timed, `W,H[,W,H...]`.
    #[arg(long, value_delimiter = ',', default_value = "3840,2160,2560,1440")]
    cost_sizes: Vec<u32>,
    /// CLOUDS-COST: untimed frames before the timed ones, and the timed frames, per cell.
    #[arg(long, default_value_t = 8)]
    cost_warm: u32,
    #[arg(long, default_value_t = 72)]
    cost_frames: u32,
    /// VIEW-DISTANCE: what iterating map copies costs per view, sun and rain ([`view_cost`];
    /// needs `--start`; times the first of `--cost-sizes` with `--cost-warm`, `--cost-frames`).
    #[arg(long)]
    view_cost: bool,
    /// CLOUD-VOXELS: the cloud looks' stills, side by side ([`cloud_sheet`]; needs `--start`):
    /// `LABEL[:key=value...]` specs over the app's `[render]` defaults.
    #[arg(long, value_delimiter = ',')]
    cloud_sheet: Vec<String>,
    /// CLOUD-VOXELS: time `--cloud-sheet`'s looks (and `sky`) at 4K instead of the stills.
    #[arg(long)]
    cloud_sheet_cost: bool,
    /// CLOUD-VOXELS: per look a real-time clip ([`cloud_sheet::film`]).
    #[arg(long, value_delimiter = ',')]
    cloud_sheet_film: Vec<String>,
    /// CLOUD-VOXELS-LOOK: only these rows of `--cloud-sheet` (none: all), for quick previews.
    #[arg(long, value_delimiter = ',')]
    cloud_sheet_rows: Vec<String>,
    /// CLOUD-VOXELS-LOOK: `horizon-dusk` turned this many degrees off the sun (the disc in view
    /// beside the middle of the picture, where the opening view's landform stands).
    #[arg(long, default_value_t = 22.0, allow_negative_numbers = true)]
    cloud_sheet_sun_off: f32,
}

/// NEAREST-COPY: a save's newest `world-N.voxel` and its `flora-N.bin`, with an empty animal
/// layer (`--no-fauna`): no schema check of the animals, which are not read.
fn load_without_fauna(dir: &Path) -> Result<(World, Flora, Fauna)> {
    let tick = std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("world-")?.strip_suffix(".voxel")?.parse::<u64>().ok())
        .max()
        .with_context(|| format!("no world-N.voxel in {}", dir.display()))?;
    let read = |name: String| -> Result<Vec<u8>> {
        let bytes = std::fs::read(dir.join(&name)).with_context(|| name.clone())?;
        Ok(cubarium_voxel::savefile::decompress(&bytes)?.into_owned())
    };
    let world = World::load(&read(format!("world-{tick}.voxel"))?)?;
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&read(format!("flora-{tick}.bin"))?, &world)?;
    Ok((world, flora, Fauna::new(cubarium_voxel_fauna::FaunaConfig::default())))
}

fn load(dir: &Path, refound: bool) -> Result<(World, Flora, Fauna)> {
    let fresh = cubarium_voxel_fauna::FaunaConfig::default();
    let say = |r: Option<&cubarium_voxel_sim::refound::Refounded>| {
        if let Some(r) = r {
            eprintln!("hosted_capture: {}: {}", dir.display(), cubarium_session::load_note(r));
        }
    };
    if dir.join("world.voxel").is_file() {
        let s = if refound {
            let (s, report) = cubarium_voxel_sim::saved::load_refounding(dir, &[], &fresh).map_err(anyhow::Error::msg)?;
            say(report.as_ref());
            s
        } else {
            cubarium_voxel_sim::saved::load(dir, &[]).map_err(anyhow::Error::msg)?
        };
        Ok((s.world, s.flora, s.fauna))
    } else {
        use cubarium_session::store::{OnAnimals, load_save_metered};
        let animals = if refound { OnAnimals::Refound(&fresh) } else { OnAnimals::Refuse };
        let s = load_save_metered(dir, &Default::default(), animals)?;
        say(s.refounded.as_ref());
        Ok((s.world, s.flora, s.fauna))
    }
}

/// Where the forest and the glowcap cave are: the 32 x 32 column cell with the most stands
/// (not glowcaps), and the one with the most glowcaps under solid ground; the mean site of each.
fn scenes(world: &World, flora: &Flora) -> (Option<[f32; 3]>, Option<[f32; 3]>) {
    let view = world.view();
    let (w, d) = (view.config.width, view.config.depth);
    let mut cells: BTreeMap<(u32, u32, bool), (u32, [f64; 3])> = BTreeMap::new();
    for s in flora.view().stands {
        let site = s.site;
        let cave = s.species == Species::Glowcap;
        if cave && view.surface_y(i64::from(site.x), site.z).is_none_or(|top| top < site.y + 3) {
            continue;
        }
        let e = cells.entry((site.x / 32, site.z / 32, cave)).or_default();
        e.0 += 1;
        for (acc, v) in e.1.iter_mut().zip([site.x, site.y, site.z]) {
            *acc += f64::from(v);
        }
    }
    let best = |cave: bool| {
        cells.iter().filter(|((.., c), _)| *c == cave).max_by_key(|(_, (n, _))| *n).map(|(_, (n, sum))| {
            let m = sum.map(|v| v / f64::from(*n));
            [(m[0] as f32 + 0.5).min(w as f32), m[1] as f32 + 2.0, (m[2] as f32 + 0.5).min(d as f32)]
        })
    };
    (best(false), best(true))
}

/// COVER-WIRE-2: where the cover looks' species stand, for `--scenes`: per species, the
/// 16 x 16 column cell with the most of its stands (count and mean site), and `mosses`, the
/// cell with the most of the rarer moss where the other moss also stands.
fn cover_scenes(flora: &Flora) -> serde_json::Value {
    let species = [Species::Springturf, Species::Velvetpad, Species::Stonecushion];
    let mut cells: BTreeMap<(u32, u32), ([u32; 3], [f64; 3])> = BTreeMap::new();
    for s in flora.view().stands {
        let Some(i) = species.iter().position(|&k| k == s.species) else { continue };
        let e = cells.entry((s.site.x / 16, s.site.z / 16)).or_default();
        e.0[i] += 1;
        for (acc, v) in e.1.iter_mut().zip([s.site.x, s.site.y, s.site.z]) {
            *acc += f64::from(v);
        }
    }
    let at = |(n, sum): &([u32; 3], [f64; 3])| {
        let total = f64::from(n.iter().sum::<u32>());
        json!({"counts": n, "mean_site": sum.map(|v| (v / total * 10.0).round() / 10.0)})
    };
    let mut out = serde_json::Map::new();
    for (i, s) in species.iter().enumerate() {
        if let Some(c) = cells.values().max_by_key(|(n, _)| n[i]).filter(|(n, _)| n[i] > 0) {
            out.insert(format!("{s:?}").to_lowercase(), at(c));
        }
    }
    if let Some(c) = cells.values().max_by_key(|(n, _)| n[1].min(n[2])).filter(|(n, _)| n[1].min(n[2]) > 0) {
        out.insert("mosses".into(), at(c));
    }
    serde_json::Value::Object(out)
}

/// The named shots of `world` (see the header), then the camera file's.
fn shots(args: &Args, world: &World, flora: &Flora) -> Result<BTreeMap<String, Shot>> {
    let c = world.config();
    let (w, h, d) = (c.width as f32, c.height as f32, c.depth as f32);
    let centre = [w * 0.5, h * 0.25, d * 0.5];
    let (forest, cave) = scenes(world, flora);
    let forest = forest.unwrap_or([centre[0], h * 0.5, centre[2]]);
    let mut all = BTreeMap::from([
        ("near".to_string(), Shot { focus: forest, yaw_deg: 30.0, pitch_deg: 35.0, across: w.min(d).clamp(24.0, 96.0), perspective: false }),
        ("far".to_string(), Shot { focus: centre, yaw_deg: 30.0, pitch_deg: 35.0, across: w.max(d) * 1.25, perspective: false }),
        ("low".to_string(), Shot { focus: forest, yaw_deg: 30.0, pitch_deg: 10.0, across: w.min(d).clamp(24.0, 64.0), perspective: true }),
        // No roofed glowcaps: the forest, at the cave's framing.
        ("cave".to_string(), Shot { focus: cave.unwrap_or(forest), yaw_deg: 30.0, pitch_deg: 15.0, across: 32.0, perspective: true }),
    ]);
    if args.cameras.iter().any(|n| n == "wall") || args.orbit_camera == "wall" {
        if let Some(s) = vine_wall::shot(world,flora) { all.insert("wall".into(),s); }
    }
    if let Some(path) = &args.camera_file {
        all.extend(serde_json::from_reader::<_, BTreeMap<String, Shot>>(std::fs::File::open(path)?)?);
    }
    Ok(all)
}

/// The look items' scenes (RF-LOOK-SHOTS), for `--scenes`: shots aimed at what the GPU feed
/// changed in the plants' look, each with why it was picked, and the first tick from the
/// save's with a low sun (a `cycle` clock). Columns are read at their top solid cell, so
/// water counted here is open to the sky; plant cells are `stand::parts_of_in`'s.
/// - `reflect`: crowns of dry-sited stands with open water (2+ voxels deep) within 6
///   columns, looked at across the water toward the crowns, low.
/// - `outline`: the 12 x 12 patch with the most distinct modelled stands' crown cells, close.
/// - `submerged`: the most cells of stands wholly under a water surface, looked down on
///   steeply (lower, the tall crowns round the ponds stand in the way).
/// - `shadow`: the flattest dry 32 x 32 patch with 3 to 10 trees, for a low sun.
/// - `glyph`: the most stands of species with no baked model (dev glyphs), close.
fn look_scenes(world: &World, flora: &Flora, root: &Path) -> serde_json::Value {
    use cubarium::voxel::stand::{Part, parts_of_in};
    let view = world.view();
    let c = view.config;
    let (w, d) = (c.width as usize, c.depth as usize);
    let vm = c.voxel_m;
    let torus = matches!(c.topology, cubarium_voxel::config::Topology::Torus).then_some(c.depth);
    let col = |x: usize, z: usize| x + z * w;
    let mut top = vec![u32::MAX; w * d];
    let mut water = vec![0.0f32; w * d];
    for z in 0..d {
        for x in 0..w {
            if let Some(t) = view.surface_y(x as i64, z as u32) {
                top[col(x, z)] = t;
                water[col(x, z)] = (view.water_depth_m(x as i64, t, z as u32) / vm) as f32;
            }
        }
    }
    let fv = flora.view();
    let lib = cubarium::voxel::model::ModelLibrary::load(&root.join("assets/voxel-models"), vm).ok();
    let modelled = |s: Species| lib.as_ref().is_some_and(|l| l.plant(s).is_some());
    // Per stand: its crown and trunk cells, wrapped into the world.
    struct S { site: [u32; 3], crown: Vec<[u32; 3]>, cells: Vec<[u32; 3]>, model: bool, glowcap: bool }
    let stands: Vec<S> = fv.stands.iter().map(|st| {
        let mut crown = Vec::new();
        let mut cells = Vec::new();
        for (cell, part) in parts_of_in(fv, st, 0, torus) {
            if cell.y >= c.height || cell.z >= c.depth {
                continue;
            }
            let p = [cell.x.rem_euclid(w as i64) as u32, cell.y, cell.z];
            match part {
                Part::Crown { .. } => { crown.push(p); cells.push(p); }
                Part::Trunk(_) => cells.push(p),
                _ => {}
            }
        }
        S { site: [st.site.x % c.width, st.site.y, st.site.z], crown, cells, model: modelled(st.species), glowcap: st.species == Species::Glowcap }
    }).collect();
    let mean = |pts: &[[u32; 3]]| -> [f32; 3] {
        let n = pts.len().max(1) as f32;
        let s = pts.iter().fold([0.0f32; 3], |a, p| [a[0] + p[0] as f32, a[1] + p[1] as f32, a[2] + p[2] as f32]);
        [s[0] / n + 0.5, s[1] / n + 0.5, s[2] / n + 0.5]
    };
    let best_patch = |size: u32, score: &dyn Fn(&S) -> f32| -> Option<((u32, u32), f32)> {
        let mut acc: BTreeMap<(u32, u32), f32> = BTreeMap::new();
        for s in &stands {
            let v = score(s);
            if v > 0.0 {
                *acc.entry((s.site[0] / size, s.site[2] / size)).or_default() += v;
            }
        }
        acc.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))
    };
    let in_patch = |s: &S, size: u32, p: (u32, u32)| (s.site[0] / size, s.site[2] / size) == p;
    let mut shots = BTreeMap::new();
    let mut why = BTreeMap::new();
    // Reflections: a dry-sited stand with open water near it.
    let near_water = |s: &S| -> Option<[f32; 3]> {
        if s.glowcap || s.crown.is_empty() || water[col(s.site[0] as usize, s.site[2] as usize)] > 0.5 {
            return None;
        }
        let (mut n, mut acc) = (0.0f32, [0.0f32; 3]);
        for dz in -6i64..=6 {
            for dx in -6i64..=6 {
                let x = (i64::from(s.site[0]) + dx).rem_euclid(w as i64) as usize;
                let z = i64::from(s.site[2]) + dz;
                if z < 0 || z >= d as i64 {
                    continue;
                }
                let k = col(x, z as usize);
                if top[k] != u32::MAX && water[k] >= 2.0 {
                    n += 1.0;
                    acc = [acc[0] + (i64::from(s.site[0]) + dx) as f32, acc[1] + top[k] as f32 + water[k], acc[2] + z as f32];
                }
            }
        }
        (n >= 8.0).then(|| acc.map(|v| v / n))
    };
    if let Some((p, n)) = best_patch(16, &|s| near_water(s).map_or(0.0, |_| 1.0)) {
        let mine: Vec<&S> = stands.iter().filter(|s| in_patch(s, 16, p) && near_water(s).is_some()).collect();
        let wet: Vec<[f32; 3]> = mine.iter().filter_map(|s| near_water(s)).collect();
        let wm = wet.iter().fold([0.0f32; 3], |a, v| [a[0] + v[0], a[1] + v[1], a[2] + v[2]]).map(|v| v / wet.len() as f32);
        let crowns: Vec<[u32; 3]> = mine.iter().flat_map(|s| s.crown.iter().copied()).collect();
        let cm = mean(&crowns);
        let (dx, dz) = (cm[0] - wm[0], cm[2] - wm[2]);
        let yaw = dx.atan2(dz).to_degrees().rem_euclid(360.0);
        shots.insert("reflect", Shot { focus: [(wm[0] + cm[0]) * 0.5, wm[1] + 6.0, (wm[2] + cm[2]) * 0.5], yaw_deg: yaw, pitch_deg: 15.0, across: 64.0, perspective: true });
        why.insert("reflect", json!({"stands": n, "water_mean": wm, "crown_mean": cm}));
    }
    // Outlines: many distinct modelled crowns close together.
    if let Some((p, n)) = best_patch(12, &|s| if s.model && !s.glowcap && s.crown.len() >= 4 { 1.0 } else { 0.0 }) {
        let crowns: Vec<[u32; 3]> = stands.iter().filter(|s| in_patch(s, 12, p) && s.model && !s.glowcap).flat_map(|s| s.crown.iter().copied()).collect();
        let m = mean(&crowns);
        let hi = crowns.iter().map(|c| c[1]).max().unwrap_or(0) as f32;
        shots.insert("outline", Shot { focus: [m[0], (m[1] + hi) * 0.5, m[2]], yaw_deg: 30.0, pitch_deg: 35.0, across: 22.0, perspective: true });
        why.insert("outline", json!({"stands": n, "crown_cells": crowns.len()}));
    }
    // Submerged: plant cells under the water surface.
    // A stand counts only when all of it is under: nothing above the surface hides the rest.
    let under = |s: &S| -> Vec<[u32; 3]> {
        let wet = |p: &[u32; 3]| {
            let k = col(p[0] as usize, p[2] as usize);
            top[k] != u32::MAX && p[1] > top[k] && (p[1] as f32) < top[k] as f32 + 1.0 + water[k] - 0.5
        };
        if s.cells.iter().all(wet) { s.cells.clone() } else { Vec::new() }
    };
    if let Some((p, n)) = best_patch(16, &|s| under(s).len() as f32) {
        let cells: Vec<[u32; 3]> = stands.iter().filter(|s| in_patch(s, 16, p)).flat_map(|s| under(s)).collect();
        let m = mean(&cells);
        let k = col(m[0] as usize % w, (m[2] as usize).min(d - 1));
        let surface = top[k] as f32 + 1.0 + water[k];
        shots.insert("submerged", Shot { focus: m, yaw_deg: 30.0, pitch_deg: 75.0, across: 80.0, perspective: true });
        why.insert("submerged", json!({"cells": n, "focus_water_depth": water[k], "surface_y": surface}));
    }
    // Shadows: a few trees (crowns 6+ voxels over their site) on flat, dry, open ground.
    let tree = |s: &S| !s.glowcap && s.cells.iter().map(|c| c[1]).max().is_some_and(|y| y >= s.site[1] + 6);
    let mut ground: BTreeMap<(u32, u32), (f64, f64, f64, u32)> = BTreeMap::new();
    for z in 0..d {
        for x in 0..w {
            let k = col(x, z);
            if top[k] != u32::MAX && water[k] < 0.1 {
                let e = ground.entry((x as u32 / 32, z as u32 / 32)).or_default();
                let y = f64::from(top[k]);
                *e = (e.0 + 1.0, e.1 + y, e.2 + y * y, e.3);
            }
        }
    }
    for s in stands.iter().filter(|s| tree(s)) {
        ground.entry((s.site[0] / 32, s.site[2] / 32)).or_default().3 += 1;
    }
    let flat = |(n, sy, syy, _): &(f64, f64, f64, u32)| (syy / n - (sy / n).powi(2)).max(0.0).sqrt();
    if let Some((&p, g)) = ground.iter().filter(|(_, g)| g.0 >= 900.0 && (3..=10).contains(&g.3)).min_by(|a, b| flat(a.1).total_cmp(&flat(b.1))) {
        let crowns: Vec<[u32; 3]> = stands.iter().filter(|s| in_patch(s, 32, p) && tree(s)).flat_map(|s| s.crown.iter().copied()).collect();
        let m = mean(&crowns);
        shots.insert("shadow", Shot { focus: [m[0], (g.1 / g.0) as f32 + 1.0, m[2]], yaw_deg: 30.0, pitch_deg: 40.0, across: 128.0, perspective: true });
        why.insert("shadow", json!({"trees": g.3, "dry_columns": g.0, "ground_y_mean": g.1 / g.0, "ground_y_sd": flat(g)}));
    }
    // Dev glyphs: stands of species with no baked model.
    let glyphs = stands.iter().filter(|s| !s.model && !s.cells.is_empty()).count();
    let mut by_species: BTreeMap<String, u32> = BTreeMap::new();
    let mut all_species: BTreeMap<String, u32> = BTreeMap::new();
    for (st, s) in fv.stands.iter().zip(&stands) {
        *all_species.entry(format!("{:?}", st.species)).or_default() += 1;
        if !s.model {
            *by_species.entry(format!("{:?}", st.species)).or_default() += 1;
        }
    }
    if let Some((p, n)) = best_patch(16, &|s| if !s.model && !s.cells.is_empty() { 1.0 } else { 0.0 }) {
        let cells: Vec<[u32; 3]> = stands.iter().filter(|s| in_patch(s, 16, p) && !s.model).flat_map(|s| s.cells.iter().copied()).collect();
        let m = mean(&cells);
        shots.insert("glyph", Shot { focus: m, yaw_deg: 30.0, pitch_deg: 30.0, across: 20.0, perspective: true });
        why.insert("glyph", json!({"stands": n}));
    }
    // A low sun: the first tick from the save's with the sun 0.06 to 0.16 rad up.
    let day = &c.day;
    let now = day.sun(world.tick(), None);
    let low = matches!(day.mode, cubarium_voxel::weather::DayMode::Cycle).then(|| {
        let ticks = (day.day_s() * f64::from(cubarium_voxel::TICK_HZ)).ceil() as u64;
        let step = (ticks / 4096).max(1);
        (0..=ticks / step).map(|i| world.tick() + i * step).find(|&t| (0.06..0.16).contains(&day.sun(t, None).elevation))
    }).flatten();
    json!({
        "shots": shots, "why": why, "glyph_stands": glyphs, "glyph_species": by_species, "stand_species": all_species, "models_loaded": lib.is_some(),
        "sun_now": {"elevation": now.elevation, "phase": now.phase},
        "low_sun": low.map(|t| json!({"tick": t, "elevation": day.sun(t, None).elevation, "phase": day.sun(t, None).phase})),
    })
}

/// Night (the sun 0.1 rad under the horizon) or day (0.35 rad over it): for a `local` day
/// clock, the wall second of 2026-11-01 (UTC) nearest midnight or noon; for a `cycle` clock,
/// the first tick from the world's at which it holds (at most a day on, in 1/2048 steps).
/// `midnight` (NIGHT-LIGHT): deep night, the tick of the next day nearest phase 0.
fn light_at(world: &World, night: bool) -> (Option<f64>, Option<u64>) {
    light_at_mode(world, night, false)
}

fn light_at_mode(world: &World, night: bool, midnight: bool) -> (Option<f64>, Option<u64>) {
    use cubarium_voxel::weather::DayMode;
    let day = &world.config().day;
    let phase = if night { 0.0 } else { 0.5 };
    let off = |p: f64| ((p - phase + 1.5).rem_euclid(1.0) - 0.5).abs();
    match day.mode {
        DayMode::Local => {
            let base = 1_793_491_200.0;
            let best = (0..288).map(|i| base + f64::from(i) * 300.0).min_by(|a, b| off(day.sun(0, Some(*a)).phase).total_cmp(&off(day.sun(0, Some(*b)).phase)));
            (best, None)
        }
        DayMode::Cycle => {
            let ticks = (day.day_s() * f64::from(cubarium_voxel::TICK_HZ)).ceil() as u64;
            let step = (ticks / 2048).max(1);
            let t0 = world.tick();
            if midnight {
                return (None, (0..=ticks / step).map(|i| t0 + i * step).min_by(|a, b| off(day.sun(*a, None).phase).total_cmp(&off(day.sun(*b, None).phase))));
            }
            let holds = |t: u64| {
                let e = day.sun(t, None).elevation;
                if night { e < -0.1 } else { e > 0.35 }
            };
            (None, (0..=ticks / step).map(|i| t0 + i * step).find(|&t| holds(t)))
        }
        _ => (None, None),
    }
}

/// **QUAD-MERGE-2: the still once every fine plant the view asks for has arrived**: the settled
/// frame `f` taken again until no plant is on its way (a model building or waiting for a frame's
/// put budget, a hand-over under way: the presenter draws until none is), at most a minute (said
/// on stderr). What was on its way at the first settled frame and how long the rest took.
fn plants_arrived(live: &mut Live, f: &mut cubarium::sink::gpu::voxel::hosted::HostedFrame, name: &str) -> Result<serde_json::Value> {
    let t0 = Instant::now();
    let first = live.host.fine_plant_stats();
    let mut again = 0;
    while live.host.fine_plant_stats().is_some_and(|s| s.arriving > 0) {
        if t0.elapsed() > Duration::from_secs(60) {
            eprintln!("hosted_capture: {name} fine plants still arriving after 60 s; the still has them as they are");
            break;
        }
        live.settled(Duration::from_millis(300), Duration::from_millis(300), Duration::from_secs(8))?;
        again += 1;
    }
    // The frame whose step found nothing on its way is drawn with them all in: the newest.
    if again > 0 {
        *f = live.settled(Duration::from_millis(300), Duration::from_millis(300), Duration::from_secs(8))?;
    }
    let last = live.host.fine_plant_stats();
    let secs = t0.elapsed().as_secs_f64();
    eprintln!("hosted_capture: {name} fine plants at the first settled frame {first:?}; all in {secs:.2} s later ({again} settles): {last:?}");
    let brief = |s: Option<cubarium::voxel::fine_plants::Stats>| s.map(|s| json!({"drawn": s.drawn, "waiting": s.waiting, "pending": s.pending,
        "arriving": s.arriving, "built": s.built, "kept_bytes": s.kept_bytes, "slot_bytes": s.slot_bytes}));
    Ok(json!({"at_first_still": brief(first), "seconds_more": secs, "settles_more": again, "at_still": brief(last)}))
}

fn png(path: &Path, f: &cubarium::sink::gpu::voxel::hosted::HostedFrame) -> Result<()> {
    cubarium_gpu::target::write_png(path, f.width, f.height, &f.rgba)
}

fn wait_for_vines(live: &mut Live, detail: bool, camera: &str) -> Result<cubarium::voxel::vine_fine::draw::Counts> {
    let deadline = Instant::now() + Duration::from_secs(140);
    loop {
        if let Some((n, c)) = live.host.vine_counts()
            && (!detail || n > 0) && c.waiting == 0 && c.fading == 0 {
            return Ok(c);
        }
        if let Some(e) = live.host.error() { bail!("{e}"); }
        ensure!(Instant::now() < deadline, "vine wall did not finish at {camera}: {:?}", live.host.vine_counts());
        live.drain();
        std::thread::sleep(Duration::from_millis(4));
    }
}

/// `seconds` of real time at `fps`: the newest frame drawn in each slot (a slot no frame
/// fell in repeats the one before, the first the picture already up), `during(elapsed)`
/// called between frames.
fn record(live: &mut Live, dir: &Path, seconds: f64, fps: u32, mut during: impl FnMut(&Live, f64)) -> Result<u32> {
    std::fs::create_dir_all(dir)?;
    let slots = (seconds * f64::from(fps)).round().max(1.0) as usize;
    let mut kept: Vec<Option<cubarium::sink::gpu::voxel::hosted::HostedFrame>> = (0..slots).map(|_| None).collect();
    let mut last = live.latest.clone();
    let start = Instant::now();
    loop {
        let e = start.elapsed().as_secs_f64();
        if e >= seconds {
            break;
        }
        during(live, e);
        if let Some(f) = live.drain() {
            let slot = ((start.elapsed().as_secs_f64() * f64::from(fps)) as usize).min(slots - 1);
            kept[slot] = Some(f);
        }
        if let Some(err) = live.host.error() {
            bail!("the renderer failed: {err}");
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    // A slot before the clip's first new frame shows the picture already up.
    let mut drawn = 0;
    for (i, slot) in kept.into_iter().enumerate() {
        if slot.is_some() {
            drawn += 1;
            last = slot;
        }
        let f = last.as_ref().context("no frame before or in the clip's first slot")?;
        png(&dir.join(format!("{i:06}.png")), f)?;
    }
    Ok(drawn)
}

fn found(args: &Args, root: &Path) -> Result<()> {
    let to = args.save_to.as_ref().context("--found needs --save-to DIR")?;
    ensure!(args.size.len() == 3, "--size W,H,D");
    let session = Session::new(SessionOptions::default());
    let spec = WorldSpec {
        config: Some(root.join(&args.sim_config)),
        size: Some([args.size[0], args.size[1], args.size[2]]),
        topology: Some(if args.topology == "ring" { cubarium_voxel::config::Topology::Ring } else { cubarium_voxel::config::Topology::Torus }),
        seed: Some(args.seed),
        sets: args.sets.clone(),
        ..Default::default()
    };
    session.generate_candidates_seeded(&spec, &[Some(args.seed)]).map_err(anyhow::Error::msg)?;
    let deadline = Instant::now() + Duration::from_secs(600);
    while !session.candidate_ready(0) {
        ensure!(Instant::now() < deadline, "no candidate in 600 s");
        std::thread::sleep(Duration::from_millis(50));
    }
    session.promote(0).map_err(anyhow::Error::msg)?;
    loop {
        let info = session.founding();
        match info.state.as_str() {
            "founding" => {}
            "failed" | "cancelled" => bail!("the founding {}: {:?}", info.state, info.told),
            _ if session.status().running => break,
            _ => {}
        }
        ensure!(Instant::now() < deadline, "the world was not founded in 600 s ({} {} {:.2})", info.state, info.phase, info.progress);
        std::thread::sleep(Duration::from_millis(200));
    }
    let meta = loop {
        match session.save_blocking(to, Duration::from_secs(120)) {
            Ok(m) => break m,
            Err(e) if Instant::now() < deadline => {
                eprintln!("hosted_capture: not saved yet ({e}); retrying");
                std::thread::sleep(Duration::from_millis(500));
            }
            Err(e) => bail!("the founded world was not saved: {e}"),
        }
    };
    println!("hosted_capture: founded {:?} {} world (seed {}) saved to {} at tick {}", args.size, args.topology, args.seed, to.display(), meta.tick);
    session.close();
    Ok(())
}

/// HORIZON's stills and clips (`--horizons`).
/// HORIZON-CURVE: markers far from the focus. The pointer goes to the picture's middle column
/// at a fifth, three tenths, two fifths and half of its height; the app's pick names the cell
/// drawn there, and the app's marker projection (`free_world_screen`, what the Godot view's
/// labels and orders use) puts that cell's picked face back on the picture. Each mark: the
/// pointer, the cell, where the marker lands, and how far the cell lies from the focus. A
/// marker that does not follow the curve lands far from its pointer (by the drop, tens of
/// pixels) out there; one that does lands within about a voxel's pixels.
fn horizon_marks(args: &Args, live: &mut Live) -> Result<Vec<serde_json::Value>> {
    let mut marks = Vec::new();
    for frac in [0.2f32, 0.3, 0.4, 0.5] {
        let at = (args.width / 2, (args.height as f32 * frac) as u32);
        live.host.free_set_pointer(Some(at), 0.0);
        let mut pick = None;
        for _ in 0..12 {
            live.settled(Duration::from_millis(150), Duration::from_millis(100), Duration::from_secs(4))?;
            if let Some(p) = live.host.free_pick().filter(|p| p.at == at) {
                pick = Some(p);
                break;
            }
        }
        let Some(p) = pick else {
            marks.push(json!({"at": [at.0, at.1], "pick": "none landed"}));
            continue;
        };
        let Some(h) = p.hit else {
            marks.push(json!({"at": [at.0, at.1], "sky": true}));
            continue;
        };
        let n: [f32; 3] = match h.face { 0 => [0., 0., -1.], 1 => [0., 1., 0.], 2 => [0., 0., 1.], 3 => [-1., 0., 0.], 4 => [1., 0., 0.], _ => [0., -1., 0.] };
        let q = std::array::from_fn(|i| h.cell[i] as f32 + 0.5 + 0.5 * n[i]);
        let screen = live.host.free_world_screen(q);
        let f = p.cam.focus;
        let wrap = |d: f32, w: f32| d - w * (d / w).round();
        // Ground distance from the focus on the nearest lap (World 5 is 512 square).
        let ground = wrap(q[0] - f[0], 512.0).hypot(wrap(q[2] - f[2], 512.0));
        marks.push(json!({"at": [at.0, at.1], "cell": h.cell, "face": h.face, "marker": screen.map(|s| [s.0, s.1]),
            "from_focus": ground}));
    }
    live.host.free_set_pointer(None, 0.0);
    Ok(marks)
}

fn horizons(args: &Args, live: &mut Live, out: &Path, start: Option<CoreCamera>, night: Option<[f32; 3]>, voxel_m: f64,
    shown: &mut BTreeMap<String, serde_json::Value>, clips: &mut BTreeMap<String, serde_json::Value>) -> Result<()> {
    // The opening camera as `--start` pictured it, before any `--cameras` was aimed.
    let start = start.context("--horizons needs the opening camera (--start)")?;
    let mut light = cubarium::voxel::LightConfig::default();
    // Every end at the same tilts: the camera's limit is its own setting, the same under each.
    let tilt = args.horizon_tilt;
    for name in &args.horizons {
        light.horizon = cubarium_voxel::registry::Horizon::from_name(name).with_context(|| format!("unknown horizon {name:?}"))?;
        let horizon = cubarium::sink::gpu::voxel::horizon_of(&light, voxel_m);
        live.host.free_edit_look(|look| look.horizon = horizon);
        let tilted = CoreCamera { pitch_deg: tilt, ..start };
        let mut shots = vec![(format!("start-{name}"), start, None), (format!("level-{name}"), CoreCamera { pitch_deg: 0.0, ..start }, None),
            (format!("tilt-{name}"), tilted, None)];
        if args.horizon_far > 0.0 {
            shots.push((format!("far-{name}"), CoreCamera { zoom: args.horizon_far, ..start }, None));
        }
        if night.is_some() {
            shots.push((format!("night-{name}"), tilted, night));
        }
        for (label, cam, day) in shots {
            live.host.free_edit_look(|look| look.capture_day = day);
            live.aim(&cam)?;
            let mut f = live.settled(Duration::from_millis(1200), Duration::from_millis(500), Duration::from_secs(8))?;
            // A night still is a frame drawn under the asked sky (its sun bound), not before.
            for _ in 0..20 {
                if f.capture_day == day { break; }
                f = live.settled(Duration::from_millis(500), Duration::from_millis(500), Duration::from_secs(8))?;
            }
            ensure!(f.capture_day == day, "{label}: no frame drawn under the asked sky {day:?}");
            let dir = out.join(&label);
            std::fs::create_dir_all(&dir)?;
            png(&dir.join("000000.png"), &f)?;
            let marks = if day.is_none() { horizon_marks(args, live)? } else { Vec::new() };
            shown.insert(label, json!({"asked": format!("{cam:?}"), "shown": format!("{:?}", live.host.free_shown_camera()), "tick": f.tick,
                "capture_day": day, "marks": marks}));
        }
        live.host.free_edit_look(|look| look.capture_day = None);
        if args.horizon_move > 0.0 {
            live.aim(&start)?;
            live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
            let (secs, pan) = (args.horizon_move, args.horizon_pan);
            let yaw = start.yaw_deg.to_radians();
            let drawn = record(live, &out.join(format!("move-{name}")), secs, args.fps, |l, e| {
                let k = (e / secs) as f32;
                let up = (2.0 * k).min(1.0);
                let ahead = (2.0 * k - 1.0).max(0.0) * pan;
                let want = CoreCamera {
                    pitch_deg: start.pitch_deg + (tilt - start.pitch_deg) * (up * up * (3.0 - 2.0 * up)),
                    focus: [start.focus[0] + ahead * yaw.sin(), start.focus[1], start.focus[2] + ahead * yaw.cos()],
                    ..start
                };
                if let Some(c) = l.host.free_camera() {
                    let d = want.pitch_deg - c.pitch_deg;
                    if d.abs() > 1e-3 { l.host.free_orbit(0.0, d); }
                }
                l.host.free_set_focus(want.focus);
            })?;
            clips.insert(format!("move-{name}"), json!({"seconds": secs, "frames_drawn": drawn, "tilt": tilt, "pan": pan}));
        }
    }
    Ok(())
}

/// CLOUDS' stills and clips (`--clouds`).
fn clouds(args: &Args, live: &mut Live, out: &Path, start: Option<CoreCamera>, night: Option<[f32; 3]>,
    shown: &mut BTreeMap<String, serde_json::Value>, clips: &mut BTreeMap<String, serde_json::Value>) -> Result<()> {
    use cubarium_voxel::registry::{CloudShadowFrom, CloudWeather, Clouds};
    let start = start.context("--clouds needs the opening camera (--start)")?;
    let base = cubarium::voxel::RenderConfig::default();
    let tilted = CoreCamera { pitch_deg: args.clouds_tilt, ..start };
    // A spec: a look, and `@cells` or `@smooth` for its shadows' source.
    let parse = |spec: &str| -> Result<(Clouds, Option<CloudShadowFrom>, String)> {
        let (name, from) = match spec.split_once('@') {
            Some((n, f)) => (n, Some(CloudShadowFrom::from_name(f).with_context(|| format!("unknown shadow source {f:?}"))?)),
            None => (spec, None),
        };
        let look = Clouds::from_name(name).with_context(|| format!("unknown cloud look {name:?}"))?;
        Ok((look, from, spec.replace('@', "-")))
    };
    let set = |live: &Live, look: Clouds, from: Option<CloudShadowFrom>, cover: Option<[f32; 2]>, day: Option<[f32; 3]>| {
        let render = cubarium::voxel::RenderConfig { clouds: look, clouds_shadow_from: from.unwrap_or(base.clouds_shadow_from), ..base.clone() };
        let c = cubarium::sink::gpu::voxel::clouds_of(&render);
        live.host.free_edit_look(|l| {
            l.clouds = c;
            l.capture_clouds = cover;
            l.capture_day = day;
        });
    };
    // The furthest the camera lets `cam` zoom out under the clouds now (the look set, a frame
    // drawn with it): the rig's own limit; where nothing stops it (today's painted sky), the
    // trial's (blocky, the app's other defaults), so the columns compare at one zoom; never
    // past `--clouds-far`.
    let rig_limit = |live: &mut Live, cam: &CoreCamera| -> Result<Option<f32>> {
        live.aim(&start)?;
        live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
        Ok(live.host.free_under_clouds_zoom(cam))
    };
    let limit = |live: &mut Live, cam: &CoreCamera| -> Result<f32> {
        let z = match rig_limit(live, cam)? {
            Some(z) => z,
            None => {
                let kept = live.host.free_look().map(|l| (l.clouds, l.capture_clouds, l.capture_day));
                set(live, Clouds::Blocky, None, CloudWeather::Patchy.forced(), None);
                let z = rig_limit(live, cam)?;
                if let Some((c, cover, day)) = kept {
                    live.host.free_edit_look(|l| { l.clouds = c; l.capture_clouds = cover; l.capture_day = day; });
                }
                z.unwrap_or(args.clouds_far)
            }
        };
        Ok(z.min(args.clouds_far))
    };
    // How much of the map a camera shows: its picture's width at the focus, and how far over
    // the ground (focus level, flat) its middle column reaches, from the bottom edge to the top.
    let size = live.size;
    let footprint = |cam: &CoreCamera| {
        let view = cam.view(size);
        let ground = |py: f32| {
            let (o, d) = view.rays.at([0.5 * size.0 as f32, py]);
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let t = (cam.focus[1] - o[1]) / (d[1] / l);
            let (x, z) = (o[0] + d[0] / l * t - cam.focus[0], o[2] + d[2] / l * t - cam.focus[2]);
            if d[1] < 0.0 && t.is_finite() { Some(x.hypot(z)) } else { None }
        };
        let fov = match cam.projection { cubarium_gpu::wgpu_backend::render_core::Projection::Perspective { fov_y_deg } => fov_y_deg, _ => 35.0 };
        let width = 2.0 * cam.zoom * (0.5 * fov.to_radians()).tan() * size.0 as f32 / size.1 as f32;
        json!({"zoom": cam.zoom, "eye_y": cam.eye()[1], "width_at_focus": width, "near_edge_from_focus": ground(size.1 as f32 - 0.5),
            "far_edge_from_focus": ground(0.5)})
    };
    for spec in &args.clouds {
        let (look, from, name) = parse(spec)?;
        set(live, look, from, CloudWeather::Patchy.forced(), None);
        let far = CoreCamera { zoom: limit(live, &start)?, ..start };
        let rows = [
            ("patchy-start", start, CloudWeather::Patchy, None),
            ("patchy-tilt", tilted, CloudWeather::Patchy, None),
            ("overcast-tilt", tilted, CloudWeather::Overcast, None),
            ("storm-tilt", tilted, CloudWeather::Storm, None),
            ("night-patchy-tilt", tilted, CloudWeather::Patchy, night),
            ("patchy-limit", far, CloudWeather::Patchy, None),
        ];
        for (row, cam, weather, day) in rows {
            if row.starts_with("night") && day.is_none() {
                continue;
            }
            set(live, look, from, weather.forced(), day);
            live.aim(&cam)?;
            let mut f = live.settled(Duration::from_millis(1200), Duration::from_millis(500), Duration::from_secs(8))?;
            for _ in 0..20 {
                if f.capture_day == day { break; }
                f = live.settled(Duration::from_millis(500), Duration::from_millis(500), Duration::from_secs(8))?;
            }
            ensure!(f.capture_day == day, "{row}-{name}: no frame drawn under the asked sky {day:?}");
            let label = format!("{row}-{name}");
            let dir = out.join(&label);
            std::fs::create_dir_all(&dir)?;
            png(&dir.join("000000.png"), &f)?;
            shown.insert(label, json!({"asked": format!("{cam:?}"), "shown": format!("{:?}", live.host.free_shown_camera()),
                "tick": f.tick, "weather": weather.name(), "shadow_from": from.map(|f| f.name()), "capture_day": day,
                "footprint": footprint(&cam), "sun": live.host.sun_now().map(|(d, k, c)| json!({"toward": d, "strength": k, "cover": c}))}));
        }
    }
    if args.clouds_move > 0.0 {
        let (secs, pan) = (args.clouds_move, args.horizon_pan);
        let yaw = start.yaw_deg.to_radians();
        for spec in &args.clouds_film {
            let (look, from, name) = parse(spec)?;
            set(live, look, from, CloudWeather::Patchy.forced(), None);
            let ahead = [start.focus[0] + pan * yaw.sin(), start.focus[1], start.focus[2] + pan * yaw.cos()];
            let out_zoom = limit(live, &CoreCamera { focus: ahead, ..start })?;
            live.aim(&start)?;
            live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
            let label = format!("move-{name}");
            let ease = |x: f32| { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) };
            let drawn = record(live, &out.join(&label), secs, args.fps, |l, e| {
                let k = (e / secs) as f32;
                // Pan ahead, then zoom out to the limit (evenly in its logarithm), then tilt up.
                let a = ease(3.0 * k);
                let focus = [start.focus[0] + a * (ahead[0] - start.focus[0]), start.focus[1], start.focus[2] + a * (ahead[2] - start.focus[2])];
                let zoom = (start.zoom.ln() + (out_zoom.ln() - start.zoom.ln()) * ease(3.0 * k - 1.0)).exp();
                let pitch = start.pitch_deg + (args.clouds_tilt - start.pitch_deg) * ease(3.0 * k - 2.0);
                if let Some(c) = l.host.free_camera() {
                    let d = pitch - c.pitch_deg;
                    if d.abs() > 1e-3 { l.host.free_orbit(0.0, d); }
                    if (c.zoom / zoom - 1.0).abs() > 1e-4 { l.host.free_zoom(zoom / c.zoom); }
                }
                l.host.free_set_focus(focus);
            })?;
            clips.insert(label, json!({"seconds": secs, "frames_drawn": drawn, "limit_zoom": out_zoom, "pan": pan, "tilt": args.clouds_tilt}));
        }
    }
    live.host.free_edit_look(|l| {
        l.capture_clouds = None;
        l.capture_day = None;
    });
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    let root = std::env::current_dir()?;
    if args.found {
        return found(&args, &root);
    }
    let save = args.save.as_ref().context("--save DIR is required")?;
    let (mut world, flora, fauna) = if args.no_fauna { load_without_fauna(save)? } else { load(save, args.refound)? };
    if let Some(name) = &args.stand_sites {
        let view = world.view();
        let (w, d) = (i64::from(view.config.width), i64::from(view.config.depth));
        for s in flora.view().stands.iter().filter(|s| s.species.name() == name) {
            let site = s.site;
            let mut wet = 0;
            for dz in -6..=6i64 {
                for dx in -6..=6i64 {
                    let (x, z) = ((i64::from(site.x) + dx).rem_euclid(w), (i64::from(site.z) + dz).rem_euclid(d) as u32);
                    if view.surface_y(x, z).is_some_and(|y| view.water_depth_m(x, y, z) > 0.05) {
                        wet += 1;
                    }
                }
            }
            println!("{} {} {} {} wet {wet}", name, site.x, site.y, site.z);
        }
        return Ok(());
    }
    let all = shots(&args, &world, &flora)?;
    if args.scenes {
        let (night_wall, night_tick) = light_at(&world, true);
        let (day_wall, day_tick) = light_at(&world, false);
        let c = world.config();
        println!("{}", serde_json::to_string_pretty(&json!({
            "tick": world.tick(), "dimensions": [c.width, c.height, c.depth], "topology": format!("{:?}", c.topology),
            "day_mode": format!("{:?}", c.day.mode), "day_phase": world.day_phase(),
            "night": {"wall_clock": night_wall, "tick": night_tick}, "day": {"wall_clock": day_wall, "tick": day_tick},
            "shots": all, "forest_found": scenes(&world, &flora).0.is_some(), "cave_found": scenes(&world, &flora).1.is_some(),
            "look": look_scenes(&world, &flora, &root),
            "cover": cover_scenes(&flora),
        }))?);
        return Ok(());
    }
    ensure!(args.width > 0 && args.height > 0 && args.fps > 0, "invalid size or fps");
    let out = args.gpu_capture.as_ref().context("--gpu-capture DIR is required")?;
    ensure!(!out.exists(), "capture directory already exists: {}", out.display());
    let mut chosen = BTreeMap::new();
    for name in args.cameras.iter().chain([&args.orbit_camera, &args.event_camera]) {
        ensure!(!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)), "invalid camera name {name:?}");
        chosen.insert(name.clone(), *all.get(name).with_context(|| format!("unknown camera {name:?}"))?);
    }
    for e in &args.events {
        ensure!(["shower", "plant", "dig", "run"].contains(&e.as_str()), "unknown event {e:?}");
    }
    let mut tick = args.tick;
    if args.light != "save" {
        let (wall, at) = light_at_mode(&world, args.light != "day", args.light == "midnight");
        if let Some(w) = wall {
            world.set_wall_clock(Some(w));
        }
        if let Some(t) = at {
            tick = Some(tick.unwrap_or(0).max(t));
        }
    }
    // The pit the dig clip opens: under the event camera's focus, from the column top down.
    let pit = {
        let f = chosen[&args.event_camera].focus;
        let view = world.view();
        let (cx, cz) = (f[0] as i64, f[2].max(0.0) as u32);
        let mut cells = Vec::new();
        for dz in 0..8u32 {
            for dx in 0..8i64 {
                let (x, z) = (cx - 4 + dx, (cz + dz).saturating_sub(4).min(view.config.depth - 1));
                if let Some(top) = view.surface_y(x, z) {
                    for dy in 0..6u32.min(top) {
                        cells.push((x.rem_euclid(i64::from(view.config.width)), top - dy, z));
                    }
                }
            }
        }
        cells
    };
    // HORIZON: the night sky `--light night` would reach, for `--horizon-night`'s stills.
    let night_sky = (args.horizon_night || args.clouds_night).then(|| {
        let (wall, at) = light_at(&world, true);
        let sun = world.config().day.sun(at.unwrap_or(world.tick()), wall);
        [sun.phase as f32, sun.daylight as f32, sun.elevation as f32]
    });
    let world_config = world.config().clone();
    let config = root.join(&args.config);
    let size = (args.width, args.height);
    std::fs::create_dir_all(out)?;
    let t0 = Instant::now();
    let mut live = Live::open(&config, &root, size, world, flora, fauna, !args.no_warm)?;
    live.host.set_fine_enabled(args.fine);
    if let Some(mode) = args.antialiasing { live.host.set_antialiasing(mode); }
    if let Some(d) = &args.fine_detail {
        live.host.set_fine_detail(if d == "fine" { cubarium::voxel::FineDetail::Fine } else { cubarium::voxel::FineDetail::Normal });
    }
    if let Some(scale) = &args.render_scale {
        live.host.set_render_ratio(match scale.as_str() { "100" => 1., "50" => 2., _ => 1.5 });
    }
    if let Some(v) = &args.vine_fine { live.host.set_vine_fine(v == "on"); }
    if let Some(choice) = args.sun_shadows { live.host.set_sun_shadows(choice); }
    if args.taa { live.host.free_enable_temporal(); }
    if args.indexed_plant_quads { live.host.free_edit_look(|look| look.indexed_plant_quads = true); }
    if let Some(mode) = args.figure_sun {
        mode.apply(&live);
    }
    let at = live.pause_at(tick, Duration::from_secs(1800))?;
    eprintln!("hosted_capture: paused at tick {at} after {:.1} s", t0.elapsed().as_secs_f64());
    live.first_frame(Duration::from_secs(600))?;
    eprintln!("hosted_capture: first free frame after {:.1} s", t0.elapsed().as_secs_f64());
    let frames = live.run_for(args.settle)?;
    eprintln!("hosted_capture: {frames} settle frames; generation {}", live.generation);
    ensure!(live.generation > 0, "no free frame of the world in the settle time");
    // The camera the world opens with, before any shot moves it (the night sheet's opening view).
    let night_opening = live.host.free_shown_camera();
    let mut weather_mode = None;
    if args.shower_still {
        live.session.console("weather shower");
        live.pause_at(Some(at + 40), Duration::from_secs(30))?;
        let world = live.copy_world(Duration::from_secs(10))?.0;
        let mode = world.weather().mode();
        ensure!(mode == cubarium_voxel::weather::RainMode::Shower, "shower still has weather {mode:?}");
        weather_mode = Some(format!("{mode:?}"));
    }
    let mut shown = BTreeMap::new();
    let mut opening = None;
    if args.start {
        let f = live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
        opening = live.host.free_camera();
        let dir = out.join("start");
        std::fs::create_dir_all(&dir)?;
        png(&dir.join("000000.png"), &f)?;
        shown.insert("start".to_string(), json!({"shown": format!("{:?}", live.host.free_shown_camera()), "tick": f.tick, "generation": f.generation}));
    }
    for name in &args.cameras {
        let detail = args.vine_fine.as_deref() == Some("on");
        if detail { live.host.set_vine_fine(false); }
        let cam = chosen[name].camera(size);
        live.aim(&cam)?;
        let mut f = live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
        let plants = if args.fine { plants_arrived(&mut live, &mut f, name)? } else { json!(null) };
        let mut vine = json!(null);
        if args.vine_fine.is_some() {
            if detail {
                ensure!(live.host.vine_counts().is_some_and(|(n,_)| n == 0), "could not clear the prior vine camera");
                live.host.set_vine_fine(true);
            }
            let counts = wait_for_vines(&mut live, detail, name)?;
            // Lock the same installed presenter through count, draw and readback. A free
            // handoff can still contain the preceding frame when the last bake completes.
            let (rgba, stats, reference) = live.host.with_frozen_free_frame(|gpu,r,core,look| {
                use cubarium_gpu::wgpu_backend::render_core::SunPath;
                core.set_counting(gpu,true);
                core.set_fine_clock(0.);
                core.set_presentation_seconds(Some(0.));
                core.reset_water_weather();
                let view = cam.view(size);
                let render = |core: &mut cubarium_gpu::wgpu_backend::render_core::RenderCore| -> Result<Vec<u8>> {
                    core.reset_history();
                    let phases = look.temporal.map_or(1, |settings| 2 * settings.phases());
                    let mut rgba = Vec::new();
                    for _ in 0..phases { rgba = core.render(gpu,r,&view,look,size)?.0; }
                    Ok(rgba)
                };
                let rgba = render(core)?;
                let n = core.work_counts(gpu)?;
                let tones = core.submitted_vine_cells();
                let visible = core.visible_vine_pixels(gpu,r,&view,look,size)?;
                let cached = matches!(look.sun, SunPath::Cached { .. });
                if let Some(sun) = args.sun_shadows {
                    use cubarium_voxel::registry::SunShadows;
                    ensure!(match sun {
                        SunShadows::Map => cached && !core.shadow_work_pending(),
                        SunShadows::Traced => !cached && core.hardware_sun_drawn(),
                    }, "requested sun unavailable at {name}");
                }
                ensure!(!args.taa || look.temporal.is_some(), "unexpected temporal setting at {name}");
                let stats = json!({"frames_to_ready":counts.first_ready_frame, "counts":counts,
                    "plain_pixels":n.vine_pixels, "fine_pixels":n.fine_vine_pixels,
                    "visible_fine_pick_pixels":visible, "sun":format!("{:?}",look.sun),
                    "adapter":gpu.name,"weather":weather_mode,"submitted_exposed_cells_by_level_and_tone":tones,"indexed_plant_quads":look.indexed_plant_quads,"sun_direction":r.sun_direction(),"primary":format!("{:?}",look.primary),"temporal":look.temporal.is_some()});
                let reference = if detail {
                    // VINE-PICK: forgotten (not set empty behind the presenter's back), so the
                    // presenter, which now sends only changes, starts afresh next frame.
                    core.forget_vines();
                    let plain = render(core)?;
                    Some((plain,core.work_counts(gpu)?.vine_pixels))
                } else { None };
                Ok((rgba,stats,reference))
            })?;
            f.rgba = rgba;
            vine = stats;
            if let Some((plain,pixels)) = reference {
                let dir = out.join(name);
                std::fs::create_dir_all(&dir)?;
                cubarium_gpu::target::write_png(&dir.join("plain.png"), size.0,size.1,&plain)?;
                vine["plain_reference_pixels"] = json!(pixels);
            }
            std::fs::create_dir_all(out)?;
            std::fs::write(out.join(format!("{name}-counts.json")),serde_json::to_vec_pretty(&vine)?)?;
        }
        let dir = out.join(name);
        std::fs::create_dir_all(&dir)?;
        if args.fine {
            live.host.with_frozen_free_frame(|_, _, core, _| {
                let (count, dropped, entries) = core.fine_stats().map_or((0, 0, 0), |stats| (stats.instances, stats.dropped, stats.entries));
                eprintln!("hosted_capture: {name} drew {count} fine instances ({dropped} left out, {entries} entries)");
                // PLANT-CAP: the cap's candidates and the grown plants' share of them.
                if let Some(s) = core.fine_stats() {
                    eprintln!("hosted_capture: {name} fine candidates {} entries {} (plant candidates {} entries {}; plants seen {} drawn fine {} left to their coarse cells {}); plant pass culls {}",
                        s.candidates, s.entries, s.plant_candidates, s.plant_entries, s.plants_seen, s.plants_drawn, s.plants_cut, core.culls_life(&cam.view(size)));
                }
                Ok(())
            })?;
        }
        png(&dir.join("000000.png"), &f)?;
        if args.measure_frames > 0 {
            let n = args.measure_frames;
            let measured = live.host.with_frozen_free_frame(|gpu, r, core, look| {
                let view = cam.view(size);
                let mut ms = Vec::new();
                // PLANT-CAP-2: each pass's median too, so a frame's cost can be placed.
                let mut passes: Vec<Vec<f64>> = vec![Vec::new(); 13];
                for i in 0..n {
                    core.set_fine_clock(10.0 + f64::from(i) / 60.0);
                    if let Some(t) = core.render(gpu, r, &view, look, size)?.1 {
                        ms.push(t.frame());
                        for (k, v) in [t.primary, t.raster, t.shade, t.extra, t.plants, t.plant_vis, t.plant_shade, t.figures, t.water, t.atmos,
                            t.sun_map_ms.iter().sum(), t.sun_map_ms[2], t.particles].into_iter().enumerate() {
                            passes[k].push(v);
                        }
                    }
                }
                ms.sort_by(f64::total_cmp);
                let names = ["primary", "raster", "shade", "extra", "plants", "plant_vis", "plant_shade", "figures", "water", "atmos", "sun_map", "sun_map_figures", "particles"];
                let pass_ms: serde_json::Map<String, serde_json::Value> = names.iter().zip(passes.iter_mut()).map(|(name, v)| {
                    v.sort_by(f64::total_cmp);
                    ((*name).to_string(), json!(v.get(v.len() / 2)))
                }).collect();
                let stats = core.fine_stats();
                // PLANT-CAP-2: the plant layer's draws, heaviest first (model, level, faces an entry, entries).
                let mut pd = core.fine_plant_draws();
                pd.sort_by_key(|&(_, _, f, c)| std::cmp::Reverse(u64::from(f) * u64::from(c)));
                let mut per_entry: Vec<u32> = pd.iter().flat_map(|&(_, _, f, c)| std::iter::repeat_n(f, c as usize)).collect();
                per_entry.sort_unstable();
                let q = |x: f64| per_entry.get(((per_entry.len() as f64 - 1.0) * x).round().max(0.0) as usize).copied().unwrap_or(0);
                Ok(json!({"frames": ms.len(), "gpu_ms_median": ms.get(ms.len() / 2), "gpu_ms_min": ms.first(),
                    "gpu_ms_max": ms.last(), "fine_stats": format!("{stats:?}"), "adapter": gpu.name, "pass_ms": pass_ms,
                    "plant_faces_per_entry_q": [q(0.0), q(0.5), q(0.9), q(0.99), q(1.0)],
                    "plant_draws_heaviest": pd.iter().take(16).map(|&(m, l, f, c)| json!([m, l, f, c])).collect::<Vec<_>>(),
                    "size": [size.0, size.1], "primary": format!("{:?}", look.primary), "temporal": look.temporal.is_some()}))
            })?;
            eprintln!("hosted_capture: {name} measured {measured}");
            std::fs::write(out.join(format!("{name}-gpu.json")), serde_json::to_vec_pretty(&measured)?)?;
        }
        shown.insert(name.clone(), json!({"vine":vine,"plants":plants,"asked": format!("{cam:?}"), "shown": format!("{:?}", live.host.free_shown_camera()), "tick": f.tick, "generation": f.generation}));
    }
    for arm in &args.sampling {
        let (mode, ratio, by_render) = match arm.as_str() {
            "four" => (cubarium_voxel::registry::Antialiasing::FourSamples, 1.0, false),
            "f67" => (cubarium_voxel::registry::Antialiasing::FourSamples, 1.5, false),
            "f50" => (cubarium_voxel::registry::Antialiasing::FourSamples, 2.0, false),
            "off" => (cubarium_voxel::registry::Antialiasing::Off, 1.0, false),
            "o67" => (cubarium_voxel::registry::Antialiasing::Off, 1.5, false),
            "o50" => (cubarium_voxel::registry::Antialiasing::Off, 2.0, false),
            "s100" => (cubarium_voxel::registry::Antialiasing::Smooth, 1.0, false),
            "s67" => (cubarium_voxel::registry::Antialiasing::Smooth, 1.5, false),
            "s50" => (cubarium_voxel::registry::Antialiasing::Smooth, 2.0, false),
            "s67r" => (cubarium_voxel::registry::Antialiasing::Smooth, 1.5, true),
            "s50r" => (cubarium_voxel::registry::Antialiasing::Smooth, 2.0, true),
            _ => bail!("unknown sampling arm {arm:?}"),
        };
        live.host.set_antialiasing(mode);
        live.host.set_render_ratio(ratio);
        for name in &args.cameras {
            let cam = chosen[name].camera(size);
            live.aim(&cam)?;
            live.settled(Duration::from_millis(400), Duration::from_millis(300), Duration::from_secs(8))?;
            // Each arm picks afresh: no level kept by the last arm's hysteresis.
            live.host.with_frozen_free_frame(|_, _, core, _| {
                core.set_levels_by_render_px(by_render);
                core.forget_fine_levels();
                Ok(())
            })?;
            let f = live.settled(Duration::from_millis(1200), Duration::from_millis(500), Duration::from_secs(8))?;
            let label = format!("{name}-{arm}");
            let dir = out.join(&label);
            std::fs::create_dir_all(&dir)?;
            png(&dir.join("000000.png"), &f)?;
            if args.fine {
                live.host.with_frozen_free_frame(|_, renderer, core, _| {
                    let models = core.fine_models().unwrap_or(&[]);
                    let names: Vec<String> = models.iter().map(|m| m.name.clone()).collect();
                    let faces = |m: usize, l: u8| models.get(m).and_then(|m| m.levels.get(usize::from(l))).map_or(0, |l| l.faces.len());
                    eprintln!("hosted_capture: {label} tick {} frame clock {:?} fine clock {:.3} stats {:?}",
                        f.tick, renderer.frame_clock(), core.fine_clock(), core.fine_stats().map(|s| (s.instances, s.entries, s.draws, s.per_level, s.faces, s.live, s.casters, s.cast_faces)));
                    for p in core.fine_picks() {
                        let (px_out, px_render) = if by_render { (p.px * ratio, p.px) } else { (p.px, p.px / ratio) };
                        let x = (p.ndc[0] * 0.5 + 0.5) * size.0 as f32;
                        let y = (0.5 - p.ndc[1] * 0.5) * size.1 as f32;
                        eprintln!("pick {label} key {} model {} level {} ideal {:.3} px_out {:.3} px_render {:.3} at {:.1} {:.1} faces {}",
                            p.key, names.get(p.model).map_or("?", |n| n.as_str()), p.level, p.ideal, px_out, px_render, x, y, faces(p.model, p.level));
                    }
                    Ok(())
                })?;
            }
            shown.insert(label, json!({"arm": arm, "tick": f.tick, "generation": f.generation}));
        }
    }
    if args.night_sheet {
        let (world, flora, fauna) = live.copy_world(Duration::from_secs(30))?;
        night::sheet(&mut live, out, night_opening.context("no opening camera")?, &args.night_views, args.night_wait, &world, &flora, &fauna)?;
    }
    let mut clips = BTreeMap::new();
    if !args.horizons.is_empty() {
        horizons(&args, &mut live, out, opening, night_sky, world_config.voxel_m, &mut shown, &mut clips)?;
    }
    if args.year {
        year::year(&args, &mut live, out, opening, &world_config, &mut clips)?;
    }
    if args.dusk {
        year::dusk(&args, &mut live, out, opening, &world_config)?;
    }
    if args.light_sheet {
        light::sheet(&args, &mut live, out, opening, &world_config)?;
    }
    if args.light_cost {
        light::cost(&args, &mut live, out, opening, &world_config)?;
    }
    if !args.sensor_animals.is_empty() || !args.sensor_pan.is_empty() {
        sensor::sheet(&args, &mut live, out, &world_config)?;
    }
    if !args.sensor_cost.is_empty() {
        sensor::cost(&args, &mut live, out, &world_config)?;
    }
    if !args.sensor_which.is_empty() {
        sensor::which(&args, &mut live, out, &world_config)?;
    }
    if !args.sensor_ground.is_empty() {
        sensor::ground(&args, &mut live, out, &world_config)?;
    }
    if !args.clouds.is_empty() {
        clouds(&args, &mut live, out, opening, night_sky, &mut shown, &mut clips)?;
    }
    if args.clouds_cost {
        clouds_cost::cost(&args, &mut live, out, opening, &world_config)?;
    }
    if args.view_cost {
        view_cost::cost(&args, &mut live, out, opening, &world_config)?;
    }
    if !args.cloud_sheet.is_empty() {
        cloud_sheet::sheet(&args, &mut live, out, opening, &world_config)?;
    }
    if !args.cloud_sheet_film.is_empty() {
        cloud_sheet::film(&args, &mut live, out, opening, &world_config, &mut clips)?;
    }
    // The config's rock draw, each spec's starting point (so one spec's cap does not carry on).
    let rock_base = live.host.free_look().map(|l| l.rock).unwrap_or_default();
    for spec in &args.rock_looks {
        use cubarium_gpu::wgpu_backend::render_core::rock_look::{RockLook, RockStrata};
        let (rest, cap) = match spec.split_once('@') {
            Some((rest, cap)) => (rest, Some(cap.parse::<f32>().with_context(|| format!("rock look {spec:?}: the cap amount"))?)),
            None => (spec.as_str(), None),
        };
        let (look_part, strata_part) = rest.split_once('+').unwrap_or((rest, "none"));
        let look = RockLook::from_name(look_part).with_context(|| format!("unknown rock look {look_part:?}"))?;
        let strata = RockStrata::from_name(strata_part).with_context(|| format!("unknown rock strata {strata_part:?}"))?;
        let mut rock = rock_base;
        rock.look = look;
        rock.strata = strata;
        if let Some(cap) = cap { rock.amounts.cap = cap; }
        let look_name = &spec.replace(['+', '@'], "-");
        live.host.free_edit_look(|l| l.rock = rock);
        for name in &args.cameras {
            let cam = chosen[name].camera(size);
            live.aim(&cam)?;
            let f = live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
            let label = format!("{name}-rock-{look_name}");
            let dir = out.join(&label);
            std::fs::create_dir_all(&dir)?;
            png(&dir.join("000000.png"), &f)?;
            let drawn = live.host.free_look().map(|l| l.rock);
            ensure!(drawn == Some(rock), "{label}: the free camera draws rock look {drawn:?}");
            shown.insert(label, json!({"rock_look": spec, "cap": rock.amounts.cap, "tick": f.tick, "generation": f.generation}));
        }
        if args.orbit > 0.0 {
            let cam = chosen[&args.orbit_camera].camera(size);
            live.aim(&cam)?;
            live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
            let (yaw0, deg, secs) = (cam.yaw_deg, args.orbit_degrees, args.orbit);
            let label = format!("orbit-rock-{look_name}");
            let drawn = record(&mut live, &out.join(&label), secs, args.fps, |l, e| {
                if let Some(c) = l.host.free_camera() {
                    let want = yaw0 + deg * (e / secs) as f32;
                    let d = (want - c.yaw_deg + 540.0).rem_euclid(360.0) - 180.0;
                    if d.abs() > 1e-3 {
                        l.host.free_orbit(d, 0.0);
                    }
                }
            })?;
            clips.insert(label, json!({"camera": args.orbit_camera, "seconds": secs, "degrees": deg, "frames_drawn": drawn, "rock_look": spec}));
        }
    }
    if args.vine_fill > 0. {
        let cam = chosen[&args.orbit_camera].camera(size);
        live.host.set_vine_fine(false);
        live.aim(&cam)?;
        live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
        ensure!(live.host.vine_counts().is_some_and(|(n,_)| n == 0), "cache did not clear");
        let before = live.clock().map(|c| c.tick);
        live.session.console("speed 1");
        live.session.console("p off");
        let mut started = false;
        let drawn = record(&mut live, &out.join("fill"), args.vine_fill, args.fps, |l,_| {
            if !started {
                l.host.set_vine_fine(args.vine_fine.as_deref() == Some("on"));
                started = true;
            }
        })?;
        live.session.console("p on");
        clips.insert("fill".into(), json!({"frames_drawn":drawn, "ticks":[before,live.clock().map(|c|c.tick)],
            "counts":live.host.vine_counts()}));
    }
    if args.orbit > 0.0 && args.rock_looks.is_empty() {
        let cam = chosen[&args.orbit_camera].camera(size);
        live.aim(&cam)?;
        live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
        let (yaw0, deg, secs) = (cam.yaw_deg, args.orbit_degrees, args.orbit);
        let start_counts = if let Some(v) = &args.vine_fine {
            Some(wait_for_vines(&mut live, v == "on", &args.orbit_camera)?)
        } else { None };
        if args.orbit_live { live.session.console("speed 1"); live.session.console("p off"); }
        let tick_start = live.clock().map(|c| c.tick);
        let (focus0, pan) = (cam.focus, [args.pan.first().copied().unwrap_or(0.0), args.pan.get(1).copied().unwrap_or(0.0)]);
        let pitch0 = cam.pitch_deg;
        let drawn = record(&mut live, &out.join("orbit"), secs, args.fps, |l, e| {
            if pan != [0.0; 2] {
                let k = (e / secs) as f32;
                l.host.free_set_focus([focus0[0] + pan[0] * k, focus0[1], focus0[2] + pan[1] * k]);
            }
            if let Some(c) = l.host.free_camera() {
                let want = yaw0 + deg * (e / secs) as f32;
                let d = (want - c.yaw_deg + 540.0).rem_euclid(360.0) - 180.0;
                let tilt = args.orbit_pitch_to.map_or(0.0, |to| pitch0 + (to - pitch0) * (e / secs).min(1.0) as f32 - c.pitch_deg);
                if d.abs() > 1e-3 || tilt.abs() > 1e-3 {
                    l.host.free_orbit(d, tilt);
                }
            }
        })?;
        if args.orbit_live { live.session.console("p on"); }
        clips.insert("orbit".to_string(), json!({"camera": args.orbit_camera, "start_counts":start_counts, "seconds": secs, "degrees": deg, "frames_drawn": drawn,"ticks":[tick_start,live.clock().map(|c|c.tick)]}));
    }
    for event in &args.events {
        let cam = chosen[&args.event_camera].camera(size);
        live.aim(&cam)?;
        live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
        let before = live.clock().map(|c| c.tick);
        match event.as_str() {
            "shower" => {
                live.session.console("weather shower");
                live.session.console("speed 1");
            }
            "plant" => live.session.console("speed 4"),
            _ => live.session.console("speed 1"),
        }
        live.session.console("p off");
        let mut dug = event != "dig";
        let drawn = record(&mut live, &out.join(event), args.event_seconds, args.fps, |l, e| {
            if !dug && e >= 1.0 {
                dug = true;
                for &(x, y, z) in &pit {
                    l.session.console(&format!("m {x} {y} {z} air"));
                }
            }
        })?;
        live.session.console("p on");
        let after = live.clock().map(|c| c.tick);
        clips.insert(event.clone(), json!({"camera": args.event_camera, "seconds": args.event_seconds, "frames_drawn": drawn, "ticks": [before, after], "pit_cells": if event == "dig" { pit.len() } else { 0 }}));
    }
    let stats = live.host.stats();
    std::fs::write(out.join("capture.json"), serde_json::to_vec_pretty(&json!({
        "tick": at, "light": args.light, "size": [args.width, args.height], "fps": args.fps,
        "cameras": args.cameras, "shots": chosen, "shown": shown, "clips": clips,
        "fine": args.fine, "figure_sun": format!("{:?}", args.figure_sun),
        "path": "hosted: session, pack thread, presenter, flip; free camera (core_only)",
        "stats": format!("{stats:?}"),
    }))?)?;
    live.close();
    Ok(())
}

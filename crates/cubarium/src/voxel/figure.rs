//! **Figures** (H2 of `design/handoffs/hybrid-renderer-2026-10-07.md`): the animals the GPU
//! renderer draws as models in its model pass (`cubarium_gpu::figures`) instead of stamping
//! them into the voxel texture.
//!
//! # From a tick to a frame
//!
//! - **Per tick** ([`specs`]): each animal becomes a [`Spec`] — the model it draws with
//!   (its founder's baked model for its mode and size, as the stamp chose; or the dev-mode
//!   glyph body), its place P in voxels (continuous: the pose's metres, not the cell it is
//!   in), its orientation (its heading, or pitched flat on a wall), its colours (the coat at
//!   each cell's material and band, the meal flash, starving and wounded tints, as the stamp
//!   painted), and its sleep, idle and hunker pose entries. A held lanternjaw lure is a
//!   figure of its own beside its body. Models are interned once ([`FigureModels`]) and go
//!   up to the GPU once.
//! - **Per frame** ([`FigureTrack::frame`]): positions and orientations interpolated between
//!   the two newest ticks on the frame clock, one pack interval behind it (the clock at
//!   `t` draws the figures of `t − (Tc − Tp)`, so a frame is always between two ticks that
//!   exist); the poses evaluated at that time; a birth fades in and a death fades out over
//!   `[figures] fade_s`; a model swap (a pose mode, a size bin) cross-fades over `swap_s`;
//!   in `turn = "steps"` the heading moves in `turn_steps` steps a turn, each step blended
//!   over `turn_blend_s`. In `movement = "stepped"` ([`Movement`]) the place drawn is that
//!   glide's, snapped to the world's voxel grid ([`on_grid`]: it hops a voxel at a time,
//!   as the stamp did), and the heading always moves in `turn_steps` steps, blended over
//!   `stepped_turn_blend_s` (0: a snap). The movement and subpixel placement change live
//!   ([`FigureTrack::set_motion`], the app's Settings page).
//! - **Picking** ([`FigurePick`]): the frame's figures, kept with the frame, are ray-cast
//!   per pick: the ray through a raster pixel into each figure's model frame, against its
//!   cells; the nearest cell in front of the terrain's own hit wins.

use std::sync::Arc;

use cubarium_gpu::figures::{
    CLASS_BREATHING, CLASS_LEG1, CLASS_LEG2, CLASS_NONE, CLASS_TORSO, FigureFrame, FigureInstance,
    FigureTile, FigureVoxel, PaletteEntry, crease_masks, open_faces, open_faces_by_bone,
};
use cubarium_gpu::voxel::{Breath, HeadMove, PoseEntry, pose_with};
use cubarium_voxel::VoxelView;
use cubarium_voxel_fauna::{Animal, DT, FaunaView, Founder, MobilityMode, State};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::present::srgb_linear;

use super::animal::{self, AnimalPart, Animals};
use super::appearance;
use super::colours;
use super::hunker;
use super::idle;
use super::model::{ModelCell, ModelLibrary, Tag};
use super::rig::{self, AnimalRig};
use super::sleep;

// --- the config ---------------------------------------------------------------------------

/// FEED-RIG (`design/handoffs/feeding-motion-rig-2026-10-09.md`): whether a rigged animal's
/// clip is drawn. Each cube turns with its bone (Wrysk picked the turned cubes, 2026-10-10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RigDraw {
    /// Each cube turns with its bone (its corners transformed): a bent neck's cubes tilt.
    #[default]
    Turn,
    /// The clip is not drawn: rigged animals stand as baked while they crop.
    Off,
}

/// How the GPU renderer draws animals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimalDraw {
    /// The model pass (H2): each animal its model, moving and turning smoothly.
    #[default]
    Models,
    /// Voxels of the world's texture, as before H2: a step a tick, four headings.
    Stamped,
}

/// How the GPU renderer draws plants (`[figures] plants`, `CUBARIUM_PLANTS`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlantDraw {
    /// Voxels of the world's texture, still, as ever (the enum's fallback; the config uses models).
    #[default]
    Stamped,
    /// The plant pass (`cubarium_gpu::plants`): every plant cell a model voxel, swaying in
    /// the breeze and growing in voxel by voxel (`[plants]`).
    Models,
}

impl PlantDraw {
    pub fn name(self) -> &'static str {
        match self {
            PlantDraw::Stamped => "stamped",
            PlantDraw::Models => "models",
        }
    }

    pub fn parse(s: &str) -> Option<PlantDraw> {
        match s {
            "stamped" => Some(PlantDraw::Stamped),
            "models" => Some(PlantDraw::Models),
            _ => None,
        }
    }
}

/// How a figure's heading turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    /// Every frame at its own angle: a turn re-rasterises the model a few pixels at a time.
    #[default]
    Free,
    /// In fine steps (`turn_steps` a turn), each step blended into the next over
    /// `turn_blend_s`.
    Steps,
}

/// How a figure moves between ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Movement {
    /// Glides between ticks: its place interpolated, turning freely or in `turn_steps` per
    /// `turn`, placed between pixels or at whole ones per `subpixel`.
    #[default]
    Smooth,
    /// Hops a voxel at a time, as the stamped animals did: its place snapped to the world's
    /// voxel grid, its heading to `turn_steps` headings a turn (each change blended over
    /// `stepped_turn_blend_s`, 0: a snap), at whole pixels. `turn` and `subpixel` do not
    /// apply.
    Stepped,
}

impl Movement {
    pub fn name(self) -> &'static str {
        match self {
            Movement::Smooth => "smooth",
            Movement::Stepped => "stepped",
        }
    }

    pub fn parse(s: &str) -> Option<Movement> {
        match s {
            "smooth" => Some(Movement::Smooth),
            "stepped" => Some(Movement::Stepped),
            _ => None,
        }
    }
}

/// The two figure settings a viewer changes live (the app's Settings page): what
/// [`FigureTrack::set_motion`] takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FigureMotion {
    pub movement: Movement,
    pub subpixel: bool,
}

/// Which of the live settings the process environment named at startup
/// ([`FigureConfig::apply_env_overrides`]): `CUBARIUM_ANIMALS` names both,
/// `CUBARIUM_ANIMAL_SUBPIXEL` the placement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnvPins {
    pub movement: bool,
    pub subpixel: bool,
}

impl EnvPins {
    /// The settings named by `CUBARIUM_ANIMALS` = `animals` and `CUBARIUM_ANIMAL_SUBPIXEL`
    /// = `subpixel` (either unset: `None`): any preset names the movement; `crisp` and
    /// `smooth` name the placement too, `stepped` and `classic` leave it.
    pub fn of(animals: Option<&str>, subpixel: Option<&str>) -> EnvPins {
        EnvPins {
            movement: animals.is_some(),
            subpixel: subpixel.is_some() || matches!(animals, Some("crisp" | "smooth")),
        }
    }
}

impl FigureMotion {
    /// A viewer's stored settings as they apply when a renderer starts: each one the
    /// environment named keeps the environment's value (`env`), the rest are the viewer's.
    /// Settings changed while it runs apply whole ([`FigureTrack::set_motion`]).
    pub fn at_startup(stored: FigureMotion, env: FigureMotion, pins: EnvPins) -> FigureMotion {
        FigureMotion {
            movement: if pins.movement { env.movement } else { stored.movement },
            subpixel: if pins.subpixel { env.subpixel } else { stored.subpixel },
        }
    }
}

/// `[figures]`: the model pass's presentation (H2). Presentation only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FigureConfig {
    /// `"models"` (the default) or `"stamped"` (the pre-H2 look, for comparison).
    pub animals: AnimalDraw,
    /// `"smooth"` (the default) or `"stepped"` ([`Movement`]).
    pub movement: Movement,
    /// `"free"` (the default) or `"steps"`, in smooth movement.
    pub turn: Turn,
    /// Headings a full turn in `turn = "steps"`, and in stepped movement.
    pub turn_steps: u32,
    /// Seconds of sim time one step's blend takes in `turn = "steps"`.
    pub turn_blend_s: f64,
    /// Seconds of sim time a heading step's blend takes in stepped movement: 0 (the
    /// default) snaps.
    pub stepped_turn_blend_s: f64,
    /// Seconds of sim time a born animal fades in over, and a dead one out.
    pub fade_s: f64,
    /// Seconds of sim time a model swap (a pose mode, a size bin) cross-fades over.
    pub swap_s: f64,
    /// `true` (the default): a figure is placed between raster pixels, gliding, its edge
    /// pixels blended by how much of them it covers. `false`: at the nearest whole pixel,
    /// crisp, moving a pixel at a time.
    pub subpixel: bool,
    /// Tile samples per raster-pixel axis (positive; 1 disables AA). Startup only.
    #[serde(deserialize_with = "positive_supersample")]
    pub supersample: u32,
    /// `"models"` (the default, Wrysk 2026-10-08) or `"stamped"` ([`PlantDraw`]): plants drawn
    /// by the plant pass, swaying and growing in (`[plants]`), or in the world's voxels, still.
    /// Startup only.
    pub plants: PlantDraw,
    /// `"turn"` (the default) or `"off"` ([`RigDraw`]): whether a rigged animal's clip is
    /// drawn, each cube turned with its bone.
    pub rig: RigDraw,
    /// `[figures.idle.<founder>]` (RIG-STATES round 5): how often each founder's idle
    /// actions come and how likely each is ([`idle::IdleActions`]).
    pub idle: idle::IdleConfig,
    /// POSE-FAR: the free camera's picture leaves out (does not pose or draw) an animal whose
    /// body spans fewer pixels across than this in every copy of the world it draws (its
    /// sphere's diameter; the followed and highlighted ones are always drawn). 0: every size.
    pub pose_min_px: f64,
    /// POSE-FAR: an animal out of view stays posed for its shadow only while the shadow spans
    /// at least this many pixels on what is in view. 0: every size.
    pub shadow_min_px: f64,
    /// POSE-PAR: threads that pose the animals each picture: the presenter and
    /// `pose_threads - 1` helpers made from it, so on its own CPUs (its reserve), not the
    /// sim's. 1: the presenter alone. Startup only.
    pub pose_threads: usize,
}

fn positive_supersample<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let n = u32::deserialize(d)?;
    if n == 0 {
        return Err(serde::de::Error::custom("figures.supersample must be a positive integer"));
    }
    Ok(n)
}

impl Default for FigureConfig {
    fn default() -> FigureConfig {
        FigureConfig {
            animals: AnimalDraw::Models,
            movement: Movement::Smooth,
            turn: Turn::Free,
            turn_steps: 16,
            turn_blend_s: 0.1,
            stepped_turn_blend_s: 0.0,
            fade_s: 0.5,
            swap_s: 0.3,
            subpixel: true,
            supersample: 2,
            plants: PlantDraw::Models,
            rig: RigDraw::Turn,
            idle: idle::IdleConfig::default(),
            pose_min_px: 1.5,
            shadow_min_px: 1.5,
            pose_threads: 4,
        }
    }
}

/// The `CUBARIUM_ANIMALS` presets.
pub const PRESETS: &str = "classic, crisp, smooth, stepped";

impl FigureConfig {
    /// The live settings ([`FigureMotion`]) this config draws with.
    pub fn motion(&self) -> FigureMotion {
        FigureMotion { movement: self.movement, subpixel: self.subpixel }
    }

    /// This config with the live settings `m`.
    pub fn with_motion(&self, m: FigureMotion) -> FigureConfig {
        FigureConfig { movement: m.movement, subpixel: m.subpixel, ..self.clone() }
    }

    /// Apply a per-run preset, then the turn, placement and AA overrides. Missing values
    /// preserve the presentation config; this is pure so tools and tests need not edit
    /// the process environment.
    pub fn with_overrides(
        &self,
        animals: Option<&str>,
        turn: Option<&str>,
        subpixel: Option<&str>,
        supersample: Option<&str>,
    ) -> anyhow::Result<Self> {
        let mut cfg = self.clone();
        match animals {
            None => {}
            Some("classic") => cfg.animals = AnimalDraw::Stamped,
            Some("crisp") => {
                cfg.animals = AnimalDraw::Models;
                cfg.movement = Movement::Smooth;
                cfg.subpixel = false;
                cfg.turn = Turn::Steps;
                cfg.turn_steps = 8;
            }
            Some("smooth") => {
                cfg.animals = AnimalDraw::Models;
                cfg.movement = Movement::Smooth;
                cfg.subpixel = true;
                cfg.turn = Turn::Free;
            }
            Some("stepped") => {
                cfg.animals = AnimalDraw::Models;
                cfg.movement = Movement::Stepped;
            }
            Some(value) => anyhow::bail!(
                "unknown CUBARIUM_ANIMALS value {value:?}; valid values: {PRESETS}"
            ),
        }
        if let Some(value) = turn {
            if value == "free" {
                cfg.turn = Turn::Free;
            } else {
                let steps = value
                    .parse::<u32>()
                    .ok()
                    .filter(|&n| n > 0 && value.bytes().all(|b| b.is_ascii_digit()));
                cfg.turn_steps = steps.ok_or_else(|| anyhow::anyhow!(
                    "unknown CUBARIUM_ANIMAL_TURN value {value:?}; valid values: free or a positive integer (1..={})",
                    u32::MAX
                ))?;
                cfg.turn = Turn::Steps;
            }
        }
        match subpixel {
            None => {}
            Some("0") => cfg.subpixel = false,
            Some("1") => cfg.subpixel = true,
            Some(value) => anyhow::bail!(
                "unknown CUBARIUM_ANIMAL_SUBPIXEL value {value:?}; valid values: 0, 1"
            ),
        }
        if let Some(value) = supersample {
            cfg.supersample = value.parse::<u32>().ok()
                .filter(|&n| n > 0 && value.bytes().all(|b| b.is_ascii_digit()))
                .ok_or_else(|| anyhow::anyhow!(
                    "unknown CUBARIUM_ANIMAL_AA value {value:?}; valid values: a positive integer (1..={})",
                    u32::MAX
                ))?;
        }
        Ok(cfg)
    }

    /// `CUBARIUM_PLANTS` applied: `models` or `stamped`, or anything else refused with the
    /// valid values named. Pure, like [`FigureConfig::with_overrides`].
    pub fn with_plants(&self, plants: Option<&str>) -> anyhow::Result<Self> {
        let mut cfg = self.clone();
        if let Some(value) = plants {
            cfg.plants = PlantDraw::parse(value).ok_or_else(|| {
                anyhow::anyhow!("unknown CUBARIUM_PLANTS value {value:?}; valid values: models, stamped")
            })?;
        }
        Ok(cfg)
    }

    /// Read the process overrides once at renderer startup, and report the effective
    /// settings. Low-level sinks do not read them: explicit captures and CPU/GPU parity
    /// checks retain their own presentation config. Returns which live settings the
    /// environment named ([`EnvPins`]).
    pub fn apply_env_overrides(&mut self) -> anyhow::Result<EnvPins> {
        let read = |name: &str, valid: &str| match std::env::var(name) {
            Ok(value) => Ok(Some(value)),
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(std::env::VarError::NotUnicode(value)) => Err(anyhow::anyhow!(
                "invalid {name} value {value:?}; valid values: {valid}"
            )),
        };
        let animals = read("CUBARIUM_ANIMALS", PRESETS)?;
        let turn = read(
            "CUBARIUM_ANIMAL_TURN",
            "free or a positive integer (1..=4294967295)",
        )?;
        let subpixel = read("CUBARIUM_ANIMAL_SUBPIXEL", "0, 1")?;
        let supersample = read("CUBARIUM_ANIMAL_AA", "a positive integer (1..=4294967295)")?;
        let plants = read("CUBARIUM_PLANTS", "models, stamped")?;
        *self = self.with_overrides(animals.as_deref(), turn.as_deref(), subpixel.as_deref(), supersample.as_deref())?;
        *self = self.with_plants(plants.as_deref())?;
        eprintln!(
            "cubarium animals: animals={} movement={} turn={} turn_steps={} turn_blend_s={} stepped_turn_blend_s={} subpixel={} supersample={}; plants={}",
            match self.animals {
                AnimalDraw::Models => "models",
                AnimalDraw::Stamped => "stamped",
            },
            self.movement.name(),
            match self.turn {
                Turn::Free => "free",
                Turn::Steps => "steps",
            },
            self.turn_steps,
            self.turn_blend_s,
            self.stepped_turn_blend_s,
            self.subpixel,
            self.supersample,
            self.plants.name(),
        );
        Ok(EnvPins::of(animals.as_deref(), subpixel.as_deref()))
    }
}

#[cfg(test)]
mod preset_tests {
    use super::{AnimalDraw, EnvPins, FigureConfig, FigureMotion, Movement, PlantDraw, Turn};

    fn config() -> FigureConfig {
        FigureConfig {
            animals: AnimalDraw::Stamped,
            movement: Movement::Stepped,
            turn: Turn::Steps,
            turn_steps: 17,
            turn_blend_s: 0.75,
            stepped_turn_blend_s: 0.4,
            fade_s: 1.25,
            swap_s: 2.5,
            subpixel: false,
            supersample: 3,
            plants: PlantDraw::Models,
            rig: super::RigDraw::Off,
            idle: super::idle::IdleConfig::default(),
            pose_min_px: 3.0,
            shadow_min_px: 2.0,
            pose_threads: 3,
        }
    }

    #[test]
    fn the_plants_override_names_models_or_stamped_and_nothing_else() {
        let cfg = config();
        assert_eq!(cfg.with_plants(Some("stamped")).unwrap(), FigureConfig { plants: PlantDraw::Stamped, ..cfg.clone() });
        assert_eq!(cfg.with_plants(Some("models")).unwrap(), cfg);
        assert_eq!(cfg.with_plants(None).unwrap(), cfg);
        let err = cfg.with_plants(Some("sway")).unwrap_err().to_string();
        assert!(err.contains("CUBARIUM_PLANTS") && err.contains("models, stamped"), "{err}");
    }

    #[test]
    fn animal_presets_change_only_their_named_fields() {
        let base = config();
        assert_eq!(base.with_overrides(None, None, None, None).unwrap(), base);
        let models = FigureConfig {
            animals: AnimalDraw::Models,
            ..base.clone()
        };
        assert_eq!(
            models.with_overrides(Some("classic"), None, None, None).unwrap(),
            base
        );
        assert_eq!(
            base.with_overrides(Some("crisp"), None, None, None).unwrap(),
            FigureConfig {
                animals: AnimalDraw::Models,
                movement: Movement::Smooth,
                turn: Turn::Steps,
                turn_steps: 8,
                subpixel: false,
                ..base.clone()
            }
        );
        assert_eq!(
            base.with_overrides(Some("smooth"), None, None, None).unwrap(),
            FigureConfig {
                animals: AnimalDraw::Models,
                movement: Movement::Smooth,
                turn: Turn::Free,
                subpixel: true,
                ..base.clone()
            }
        );
        let smooth = FigureConfig { movement: Movement::Smooth, ..base.clone() };
        assert_eq!(
            smooth.with_overrides(Some("stepped"), None, None, None).unwrap(),
            FigureConfig {
                animals: AnimalDraw::Models,
                movement: Movement::Stepped,
                ..base
            },
            "stepped names the movement and the model pass, nothing else"
        );
    }

    #[test]
    fn the_live_settings_round_trip_through_a_config() {
        let base = config();
        for movement in [Movement::Smooth, Movement::Stepped] {
            for subpixel in [false, true] {
                let m = FigureMotion { movement, subpixel };
                let cfg = base.with_motion(m);
                assert_eq!(cfg.motion(), m);
                assert_eq!(FigureConfig { movement: base.movement, subpixel: base.subpixel, ..cfg }, base);
            }
        }
        for name in ["smooth", "stepped"] {
            assert_eq!(Movement::parse(name).map(Movement::name), Some(name));
        }
        assert_eq!(Movement::parse("Stepped"), None);
    }

    #[test]
    fn at_startup_the_environment_keeps_what_it_named_and_the_viewer_has_the_rest() {
        let env = FigureMotion { movement: Movement::Stepped, subpixel: false };
        let stored = FigureMotion { movement: Movement::Smooth, subpixel: true };
        let at = |movement, subpixel| FigureMotion::at_startup(stored, env, EnvPins { movement, subpixel });
        assert_eq!(at(false, false), stored, "nothing named: the viewer's settings");
        assert_eq!(at(true, true), env, "both named: the environment's");
        assert_eq!(at(true, false), FigureMotion { movement: env.movement, subpixel: stored.subpixel });
        assert_eq!(at(false, true), FigureMotion { movement: stored.movement, subpixel: env.subpixel });
        let pins = |a, s| { let p = EnvPins::of(a, s); (p.movement, p.subpixel) };
        assert_eq!(pins(None, None), (false, false));
        assert_eq!(pins(None, Some("0")), (false, true));
        assert_eq!(pins(Some("stepped"), None), (true, false));
        assert_eq!(pins(Some("crisp"), None), (true, true));
        assert_eq!(pins(Some("smooth"), None), (true, true));
    }

    #[test]
    fn turn_and_subpixel_overrides_take_precedence_over_presets() {
        let base = config();
        assert_eq!(
            base.with_overrides(Some("crisp"), Some("free"), Some("1"), None)
                .unwrap(),
            FigureConfig {
                animals: AnimalDraw::Models,
                movement: Movement::Smooth,
                turn: Turn::Free,
                turn_steps: 8,
                subpixel: true,
                ..base.clone()
            }
        );
        for steps in [1, 7, u32::MAX] {
            for preset in [None, Some("classic"), Some("crisp"), Some("smooth"), Some("stepped")] {
                let selected = base.with_overrides(preset, None, None, None).unwrap();
                let cfg = base
                    .with_overrides(preset, Some(&steps.to_string()), Some("0"), None)
                    .unwrap();
                assert_eq!(
                    cfg,
                    FigureConfig {
                        turn: Turn::Steps,
                        turn_steps: steps,
                        subpixel: false,
                        ..selected
                    }
                );
            }
        }
        assert_eq!(
            base.with_overrides(None, Some("free"), Some("1"), None).unwrap(),
            FigureConfig {
                turn: Turn::Free,
                subpixel: true,
                ..base
            }
        );
    }

    #[test]
    fn aa_override_is_positive_and_preserves_other_settings() {
        let base = config();
        for factor in [1, 2, 7, u32::MAX] {
            let cfg = base
                .with_overrides(None, None, None, Some(&factor.to_string()))
                .unwrap();
            assert_eq!(
                cfg,
                FigureConfig {
                    supersample: factor,
                    ..base.clone()
                }
            );
            let encoded = toml::to_string(&cfg).unwrap();
            assert_eq!(toml::from_str::<FigureConfig>(&encoded).unwrap(), cfg);
        }
        for value in ["", "0", "-1", "+1", "1.5", " 2", "4294967296"] {
            let error = base
                .with_overrides(None, None, None, Some(value))
                .unwrap_err()
                .to_string();
            assert!(error.contains("CUBARIUM_ANIMAL_AA"), "{error}");
            assert!(error.contains("positive integer"), "{error}");
        }
        assert!(toml::from_str::<FigureConfig>("supersample = 0").is_err());
        assert_eq!(
            toml::from_str::<FigureConfig>("").unwrap().supersample,
            FigureConfig::default().supersample
        );
    }

    #[test]
    fn bad_animal_overrides_name_the_variable_and_valid_values() {
        let base = config();
        for value in ["", "models", "Classic", " smooth"] {
            let error = base
                .with_overrides(Some(value), None, None, None)
                .unwrap_err()
                .to_string();
            assert!(error.contains("CUBARIUM_ANIMALS"), "{error}");
            assert!(error.contains("classic, crisp, smooth, stepped"), "{error}");
        }
        for value in ["", "steps", "0", "-1", "+1", "1.5", " 8", "4294967296"] {
            let error = base
                .with_overrides(None, Some(value), None, None)
                .unwrap_err()
                .to_string();
            assert!(error.contains("CUBARIUM_ANIMAL_TURN"), "{error}");
            assert!(error.contains("free or a positive integer"), "{error}");
        }
        for value in ["", "true", "false", "2", "01"] {
            let error = base
                .with_overrides(None, None, Some(value), None)
                .unwrap_err()
                .to_string();
            assert!(error.contains("CUBARIUM_ANIMAL_SUBPIXEL"), "{error}");
            assert!(error.contains("0, 1"), "{error}");
        }
        assert_eq!(
            base,
            config(),
            "an error leaves the caller's config untouched"
        );
    }
}

// --- models -------------------------------------------------------------------------------

/// A model the figures draw with ([`FigureModels`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModelId(pub u32);

/// What a model cell paints with, before a figure's colours are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Paint {
    /// A baked cell: its founder's coat at this material and band, an eye or sense patch
    /// when `accent`.
    Coat { material: u8, band: u8, accent: bool },
    /// A glyph body's style: wood, crown and heart, three entries from here.
    Style,
    /// One flat colour (the lure).
    Flat,
}

/// One cell of a model as it is built.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cell {
    offset: [i32; 3],
    paint: Paint,
    class: u8,
    head: bool,
    glyph: u8,
    /// Its rig bone (FEED-RIG), 0 the root (or no rig).
    bone: u8,
}

#[derive(Clone, Debug)]
struct ModelInfo {
    first: u32,
    count: u32,
    centre: [f32; 3],
    radius: f32,
    /// Its palette: one entry a distinct paint (three for `Style`).
    paints: Vec<Paint>,
    /// The rows its torso settles when asleep or hunkered (`sleep::Classified::drop`).
    drop: i32,
    /// Its rig and size bin, when its cells carry bones (FEED-RIG).
    rig: Option<(Arc<AnimalRig>, usize)>,
    /// Loop-only cells, face masks and bounds while every track has zero weight.
    without_tracks: Option<ModelId>,
    /// Per rig clip: an idle action that moves a bone the loop-only drawing folds away
    /// (`AnimalRig::action_needs_tracks`), so the whole drawing plays it.
    action_tracks: Vec<bool>,
}

/// Every model the figures have drawn with, interned: its cells in the GPU's layout, once.
#[derive(Clone, Debug, Default)]
pub struct FigureModels {
    voxels: Arc<Vec<FigureVoxel>>,
    uploaded: usize,
    models: Vec<ModelInfo>,
    by_key: FxHashMap<u64, ModelId>,
    /// `[figures] rig = "off"`: rigs are not drawn, so the class path poses every state.
    rig_off: bool,
}

impl FigureModels {
    /// Whether rigs are drawn (`[figures] rig`, startup only): with `false` the class path
    /// poses every state, a rig's clips or not.
    pub fn set_rig_drawn(&mut self, drawn: bool) {
        self.rig_off = !drawn;
    }

    /// Whether rigs are drawn ([`Self::set_rig_drawn`]; by default they are).
    pub fn rig_drawn(&self) -> bool {
        !self.rig_off
    }

    /// The model under `key`, built by `cells` the first time. `None` for a model with no
    /// cells, or one whose offsets do not fit a byte.
    fn intern(&mut self, key: u64, cells: impl FnOnce() -> (Vec<Cell>, i32)) -> Option<ModelId> {
        self.intern_rigged(key, None, cells)
    }

    /// [`Self::intern`] for a model whose cells carry bones of `rig`'s bin (FEED-RIG): a
    /// face between two bones is drawn ([`open_faces_by_bone`]), and the bounding sphere
    /// (what the tile holds) reaches every pose of the clip.
    fn intern_rigged(
        &mut self,
        key: u64,
        rig: Option<(Arc<AnimalRig>, usize)>,
        cells: impl FnOnce() -> (Vec<Cell>, i32),
    ) -> Option<ModelId> {
        if let Some(&id) = self.by_key.get(&key) {
            return Some(id);
        }
        let (cells, drop) = cells();
        self.intern_cells(key, rig, cells, drop)
    }

    fn intern_cells(
        &mut self, key: u64, rig: Option<(Arc<AnimalRig>, usize)>, cells: Vec<Cell>, drop: i32,
    ) -> Option<ModelId> {
        if let Some(&id) = self.by_key.get(&key) {
            return Some(id);
        }
        if cells.is_empty()
            || cells.len() > cubarium_gpu::figures::MAX_VOXELS.saturating_sub(self.voxels.len())
            || cells.iter().any(|c| c.offset.iter().any(|&o| !(-120..=120).contains(&o)))
        {
            return None;
        }
        let mut paints: Vec<Paint> = Vec::new();
        let mut entry = Vec::with_capacity(cells.len());
        for c in &cells {
            let at = match paints.iter().position(|p| *p == c.paint) {
                Some(i) => i,
                None => {
                    paints.push(c.paint);
                    paints.len() - 1
                }
            };
            entry.push(at);
        }
        // The palette's place of each paint: `Style` takes three entries.
        let mut place = Vec::with_capacity(paints.len());
        let mut n = 0usize;
        for p in &paints {
            place.push(n);
            n += if *p == Paint::Style { 3 } else { 1 };
        }
        if n > 255 {
            return None;
        }
        let offsets: Vec<[i8; 3]> = cells.iter().map(|c| c.offset.map(|o| o as i8)).collect();
        let open = if rig.is_some() {
            open_faces_by_bone(&offsets, &cells.iter().map(|c| c.bone).collect::<Vec<_>>())
        } else {
            open_faces(&offsets)
        };
        // A rigged cell's lip: open unless the cell over it is on its own lip bone
        // (`AnimalRig::lip_bones`), so a bone that parts only in a state's transition keeps
        // the resting body's lips.
        let lips: Option<Vec<bool>> = rig.as_ref().map(|(r, bin)| {
            let lip = r.lip_bones(*bin);
            let of = |b: u8| lip.get(usize::from(b)).copied().unwrap_or(0);
            let at: FxHashMap<[i8; 3], u8> = offsets.iter().copied().zip(cells.iter().map(|c| c.bone)).collect();
            offsets
                .iter()
                .zip(&cells)
                .map(|(o, c)| at.get(&[o[0], o[1].wrapping_add(1), o[2]]).is_none_or(|&up| of(up) != of(c.bone)))
                .collect()
        });
        let creases = crease_masks(&offsets);
        let voxels = Arc::make_mut(&mut self.voxels);
        let first = voxels.len() as u32;
        for (i, ((((c, o), &e), &op), &crease)) in cells
            .iter()
            .zip(&offsets)
            .zip(&entry)
            .zip(&open)
            .zip(&creases)
            .enumerate()
        {
            let v = FigureVoxel::new(*o, place[e] as u8, c.class, c.head, op, c.glyph)
                .with_creases(crease)
                .with_bone(c.bone);
            voxels.push(match &lips {
                Some(l) => v.with_lip(l[i]),
                None => v,
            });
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for c in &cells {
            let b = [c.offset[0] as f32 - 0.5, c.offset[1] as f32, c.offset[2] as f32 - 0.5];
            for i in 0..3 {
                lo[i] = lo[i].min(b[i]);
                hi[i] = hi[i].max(b[i] + 1.0);
            }
        }
        let centre = [0, 1, 2].map(|i| 0.5 * (lo[i] + hi[i]));
        let half = [0, 1, 2].map(|i| 0.5 * (hi[i] - lo[i]));
        // A margin of a voxel: a settling head dips below the body's box.
        let mut radius = (half[0] * half[0] + half[1] * half[1] + half[2] * half[2]).sqrt() + 1.0;
        // the states' reach: an idle action stays inside it and the voxel's margin
        // (`an_idle_action_stays_inside_the_figures_tile`), so it changes no other frame
        if let Some((rig, bin)) = &rig {
            radius = radius.max(rig_reach(&cells, centre, rig, *bin, false) + 1.0);
        }
        let id = ModelId(self.models.len() as u32);
        self.models.push(ModelInfo {
            first,
            count: cells.len() as u32,
            centre,
            radius,
            paints,
            drop,
            rig: rig.clone(),
            without_tracks: None,
            action_tracks: rig.as_ref().map_or_else(Vec::new, |(r, bin)| {
                (0..r.clips.len()).map(|c| r.clips[c].mode == rig::ClipMode::Action && r.action_needs_tracks(*bin, c)).collect()
            }),
        });
        self.by_key.insert(key, id);
        if let Some((rig, bin)) = rig && let Some(rest) = rig.without_tracks(bin) {
            let rest_cells = cells.into_iter().map(|mut c| {
                c.bone = rest.bone_of(bin, c.offset);
                c
            }).collect();
            let rest_key = hash_of(&(key, "without_tracks"));
            let rest = self.intern_cells(rest_key, Some((Arc::new(rest), bin)), rest_cells, drop);
            self.models[id.0 as usize].without_tracks = rest;
        }
        Some(id)
    }

    /// Cells not yet on the GPU: where they start and what they are.
    pub fn pending(&self) -> (usize, &[FigureVoxel]) {
        (self.uploaded, &self.voxels[self.uploaded..])
    }

    /// The GPU holds every cell so far.
    pub fn uploaded(&mut self) {
        self.uploaded = self.voxels.len();
    }

    /// Every cell, for picking.
    pub fn voxels(&self) -> Arc<Vec<FigureVoxel>> {
        self.voxels.clone()
    }

    fn info(&self, id: ModelId) -> &ModelInfo {
        &self.models[id.0 as usize]
    }
}

fn hash_of<T: std::hash::Hash>(t: &T) -> u64 {
    use std::hash::Hasher;
    let mut h = rustc_hash::FxHasher::default();
    t.hash(&mut h);
    h.finish()
}

fn class_code(c: Option<sleep::Class>) -> u8 {
    match c {
        None => CLASS_NONE,
        Some(sleep::Class::Torso) => CLASS_TORSO,
        Some(sleep::Class::Breathing) => CLASS_BREATHING,
        Some(sleep::Class::Leg1) => CLASS_LEG1,
        Some(sleep::Class::Leg2) => CLASS_LEG2,
    }
}

/// A baked model's cells for a figure: its coat paints, and its pose classes — the
/// sleep's, or toward its baked hunker (`toward`) — and its head, as the stamp classed
/// them (`Animals::stamp_model`).
fn baked(cells: &[ModelCell], toward: Option<&[ModelCell]>, rig: Option<(&AnimalRig, usize)>) -> (Vec<Cell>, i32) {
    let top = cells.iter().map(|m| m.offset[1]).max().unwrap_or(0);
    let local: Vec<sleep::Local> = cells
        .iter()
        .map(|m| sleep::Local {
            a: m.offset[0],
            c: m.offset[2],
            row: m.offset[1],
            bump: m.tag != Tag::Accent,
        })
        .collect();
    let k = match toward {
        Some(target) => hunker::classify(&local, target),
        None => sleep::classify(&local),
    };
    let torso = sleep::classify(&local).torso;
    let head = idle::head_of_model(&local, torso);
    let out = cells
        .iter()
        .zip(&k.class)
        .zip(&head)
        .map(|((m, &class), &head)| Cell {
            offset: m.offset,
            paint: Paint::Coat {
                material: m.material,
                band: colours::band(m.offset[1], top),
                accent: m.tag == Tag::Accent,
            },
            class: class_code(class),
            head,
            glyph: 0,
            bone: rig.map_or(0, |(r, bin)| r.bone_of(bin, m.offset)),
        })
        .collect();
    (out, k.drop)
}

// --- a tick's figures ---------------------------------------------------------------------

/// How a figure is turned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Orient {
    /// Standing, heading `h` (radians from +z toward +x; the model's forward +x faces it).
    Ground(f64),
    /// Pitched flat on a wall: the model's x, y and z axes in the world.
    Axes([[f64; 3]; 3]),
}

impl Orient {
    /// The model's axes in the world: forward `(sin h, 0, cos h)`, up, side
    /// `(−cos h, 0, sin h)`, the stamp's quarter turns at the quarter headings
    /// (`model::turn`).
    pub fn axes(self) -> [[f64; 3]; 3] {
        match self {
            Orient::Ground(h) => {
                let (s, c) = h.sin_cos();
                [[s, 0.0, c], [0.0, 1.0, 0.0], [-c, 0.0, s]]
            }
            Orient::Axes(a) => a,
        }
    }
}

/// A figure's pose this tick: its body's entry and, while its head moves, its head's, and
/// the breaths at the tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoseSpec {
    pub tick: u64,
    pub body: PoseEntry,
    pub head: Option<PoseEntry>,
    pub sleep: Breath,
    pub idle: Breath,
    /// The rest states its rig plays as clips (FEED-ROLLOUT, RIG-STATES): while the rig is
    /// drawn, each such state's class-path move stands down; the breaths stay.
    pub rig: RigStates,
}

/// Which rest states a figure's rig has a clip for (FEED-ROLLOUT's loftstrider `asleep`,
/// RIG-STATES): while the rig is drawn, the clip moves the body in that state in place of
/// the class path's — the sleep's settle, the idle head move, the hunker's settle — and the
/// sleep and idle breaths stay on the class path, on top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RigStates {
    pub asleep: bool,
    pub idle: bool,
    pub hunker: bool,
}

impl RigStates {
    /// The states `rig` has a clip for.
    pub fn of(rig: &AnimalRig) -> RigStates {
        RigStates {
            asleep: rig.clip("asleep").is_some(),
            idle: rig.clip("idle").is_some() || !rig.actions().is_empty(),
            hunker: rig.clip("hunker").is_some(),
        }
    }

    /// Entry `e` with the moves of the states the rig plays taken out.
    fn stand_down(self, e: &PoseEntry) -> PoseEntry {
        PoseEntry {
            sleep: if self.asleep { 0.0 } else { e.sleep },
            sleep_rate: if self.asleep { 0.0 } else { e.sleep_rate },
            hunker: if self.hunker { 0.0 } else { e.hunker },
            hunker_rate: if self.hunker { 0.0 } else { e.hunker_rate },
            head: if self.idle { HeadMove::NONE } else { e.head },
            ..*e
        }
    }
}

impl PoseSpec {
    /// Settle and breath of body and head, voxels, `ticks` after the staged tick; with
    /// `rig_on` (the rig drawn) the states its rig plays ([`RigStates`]) move it by their
    /// clips instead, and it keeps the breaths.
    fn at(&self, ticks: f64, rig_on: bool) -> [f32; 4] {
        let t = ticks as f32;
        let at = |e: &PoseEntry| {
            let p = pose_with(self.sleep, self.idle, e, t);
            if rig_on && self.rig != RigStates::default() {
                (pose_with(self.sleep, self.idle, &self.rig.stand_down(e), t).settle, p.breath)
            } else {
                (p.settle, p.breath)
            }
        };
        let b = at(&self.body);
        let h = self.head.as_ref().map_or(b, at);
        [b.0.min(2.0), b.1, h.0.min(2.0), h.1]
    }
}

/// One figure in one tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    /// The animal, and which of its figures (0 its body, 1 its lure).
    pub key: (u64, u8),
    pub model: ModelId,
    /// P: where the model's anchor is, voxels.
    pub pos: [f64; 3],
    pub orient: Orient,
    pub palette: Vec<PaletteEntry>,
    pub pose: Option<PoseSpec>,
    /// Its rig's clips this tick, each while its state holds or it eases out of it
    /// (FEED-RIG, FEED-ROLLOUT): at most one per state of the rig (an aimed state's first
    /// clip; the rig blends the rest by the aim).
    pub clips: Vec<ClipSpec>,
    /// Where its aimed clips reach (FEED-ROLLOUT round 2, [`rig::AimTrack`]): its last
    /// bite's height and bearing, eased; `None` with no bite or no aimed clip.
    pub aim: Option<rig::AimTrack>,
}

/// One of a figure's rig clips at a tick: which clip of its rig, its weight (before the
/// ease) and change per tick, and how far a loop runs ahead of the frame clock (its own
/// phase; 0 for a track); for an idle action (RIG-STATES round 5), the tick it starts and
/// the ticks it plays (its weight the idle's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipSpec {
    pub clip: u8,
    pub tick: u64,
    pub weight: f32,
    pub rate: f32,
    pub phase_s: f64,
    pub action: Option<(i64, i64)>,
}

impl ClipSpec {
    /// The eased clip weight `ticks` after the staged tick.
    fn at(&self, ticks: f64) -> f64 {
        rig::ease(f64::from(self.weight) + f64::from(self.rate) * ticks)
    }
}

/// How far any cell of a rigged model reaches from `centre` over its clips, voxels: each
/// clip alone at every sampled frame, at the full weight and on the way to it, and each
/// loop over the others' last frames; an aimed clip also at each of its state's aims, at
/// every step of the rig's symmetry. Its idle actions (each variant, as a loop is) only
/// with `actions`.
fn rig_reach(cells: &[Cell], centre: [f32; 3], rig: &AnimalRig, bin: usize, actions: bool) -> f32 {
    let mut bones = Vec::new();
    let mut reach = 0.0f32;
    let mut poses: Vec<(Vec<rig::ClipAt>, Option<rig::Aim>)> = Vec::new();
    let aims_of = |c: usize| -> Vec<Option<rig::Aim>> {
        let Some(b) = rig.bins.get(bin) else { return vec![None] };
        if b.aims.get(c).copied().flatten().is_none() {
            return vec![None];
        }
        let steps = rig.symmetry.as_ref().map_or(1, |s| s.order);
        let step = rig.symmetry.as_ref().map_or(0.0, |s| s.step());
        let state = &rig.clips[c].state;
        let heights = rig.clips.iter().enumerate().filter(|(_, k)| &k.state == state).filter_map(|(o, _)| b.aims[o]);
        heights
            .flat_map(|h| (0..steps).map(move |m| Some(rig::Aim { weight: 1.0, height_m: h, bearing_rad: m as f64 * step })))
            .collect()
    };
    // a state's first clip (an aimed state's others are blended in by the aim), and every
    // idle action's every variant; an action is never one of a loop's others
    let first = |o: usize| rig.clips[o].mode != rig::ClipMode::Action && rig.clip(&rig.clips[o].state) == Some(o);
    for (c, clip) in rig.clips.iter().enumerate() {
        if if clip.mode == rig::ClipMode::Action { !actions } else { !first(c) } {
            continue;
        }
        let aims = aims_of(c);
        for f in 0..clip.frames {
            let t = f as f64 / clip.fps;
            for w in [0.25, 0.5, 0.75, 1.0] {
                // a track's frame f is where its weight reaches it
                let w = match clip.mode {
                    rig::ClipMode::Loop | rig::ClipMode::Action => w,
                    rig::ClipMode::Track if w < 1.0 => continue,
                    rig::ClipMode::Track => f as f64 / (clip.frames.max(2) - 1) as f64,
                };
                let at = vec![rig::ClipAt { clip: c, time_s: t, weight: w }];
                if w < 1.0 {
                    poses.push((at, None));
                } else {
                    poses.extend(aims.iter().map(|&aim| (at.clone(), aim)));
                }
            }
            if clip.mode != rig::ClipMode::Track {
                let others = (0..rig.clips.len()).filter(|&o| o != c && first(o));
                poses.push((
                    others
                        .map(|o| rig::ClipAt { clip: o, time_s: 0.0, weight: 1.0 })
                        .chain([rig::ClipAt { clip: c, time_s: t, weight: 1.0 }])
                        .collect(),
                    None,
                ));
            }
        }
    }
    for (pose, aim) in &poses {
        {
            rig.pose_aimed(bin, pose, *aim, &mut bones);
            for c in cells {
                let Some(b) = bones.get(usize::from(c.bone)) else { continue };
                for corner in 0..8 {
                    let p = [
                        c.offset[0] as f32 + if corner & 1 == 0 { -0.5 } else { 0.5 },
                        c.offset[1] as f32 + if corner & 2 == 0 { 0.0 } else { 1.0 },
                        c.offset[2] as f32 + if corner & 4 == 0 { -0.5 } else { 0.5 },
                    ];
                    let q = [0, 1, 2].map(|i| b[i][0] * p[0] + b[i][1] * p[1] + b[i][2] * p[2] + b[i][3]);
                    let d = [0, 1, 2].map(|i| q[i] - centre[i]);
                    reach = reach.max((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
                }
            }
        }
    }
    reach
}

/// The model a founder draws its lure with: one emitting cell at the tail, over the back.
fn lure_spec(animal: &Animal, fauna: &FaunaView<'_>, voxel_m: f64, body: &Spec, models: &mut FigureModels, emission: bool) -> Option<Spec> {
    if !(animal.founder_state.lure > 0.0) || animal.state == State::Asleep {
        return None;
    }
    let founder = animal.founder?;
    let b = fauna.config.founder(founder).body_at(animal.body);
    let back = (0.5 * b.length_m / voxel_m).round() as i32;
    let rows = ((b.height_m / voxel_m).ceil() as i32).max(1);
    let model = models.intern(hash_of(&("lure", back, rows)), || {
        (vec![Cell { offset: [-back, rows, 0], paint: Paint::Flat, class: CLASS_NONE, head: false, glyph: 0, bone: 0 }], 0)
    })?;
    let c = srgb_linear(animal::LANTERNJAW_LURE_SRGB);
    Some(Spec {
        key: (animal.id, 1),
        model,
        pos: body.pos,
        orient: body.orient,
        palette: vec![PaletteEntry { base: c, emit: emission.then_some(c) }],
        pose: None,
        clips: Vec::new(),
        aim: None,
    })
}

/// Where a body's anchor is, voxels: its pose's `x` and `z`, and its feet — on the ground
/// the top of its support face, on a wall the layer its feet have reached (continuous), a
/// flyer its base height.
fn feet(animal: &Animal, v: f64) -> [f64; 3] {
    let y = if let Some(c) = animal.mobility.climb {
        f64::from(animal.site.y) + 1.0 + c.offset_m() / v
    } else if animal.pose.y_m.is_finite() && animal.pose.y_m > 0.0 {
        animal.pose.y_m / v
    } else {
        f64::from(animal.site.y) + 1.0
    };
    [animal.pose.x / v, y, animal.pose.z / v]
}

/// A glyph body (no baked model: the dev-mode bodies, a rider): its cells as
/// [`animal::cells_of_local`] lays them, in its own frame where it has one.
fn glyph_spec(animal: &Animal, fauna: &FaunaView<'_>, v: f64, at: [f64; 3], models: &mut FigureModels, flash: f32, cond: f32) -> Option<Spec> {
    let placed = animal::cells_of_local(animal, fauna.config, 0, v);
    if placed.is_empty() {
        return None;
    }
    let framed = placed.iter().all(|(_, _, l)| l.is_some());
    let anchor = (
        (animal.pose.x / v).floor() as i64,
        i64::from(animal.site.y) + 1,
        (animal.pose.z / v).floor() as i64,
    );
    let cells: Vec<Cell> = placed
        .iter()
        .map(|(cell, part, l)| Cell {
            offset: match l {
                Some(l) if framed => [l.a, l.row, l.c],
                _ => [
                    (cell.x - anchor.0) as i32,
                    (i64::from(cell.y) - anchor.1) as i32,
                    (i64::from(cell.z) - anchor.2) as i32,
                ],
            },
            paint: Paint::Style,
            class: CLASS_NONE,
            head: matches!(part, AnimalPart::Head { .. }),
            glyph: appearance::animal_glyph(*part).0,
            bone: 0,
        })
        .collect();
    let key = hash_of(&cells.iter().map(|c| (c.offset, c.glyph)).collect::<Vec<_>>());
    let model = models.intern(key, || (cells, 0))?;
    let style = animal::animal_style(animal, flash, cond);
    let (pos, orient) = if framed {
        (at, Orient::Ground(animal.pose.heading_rad))
    } else {
        // An interim block or a crawler stood on a wall: drawn where the stamp drew it.
        (
            [anchor.0 as f64 + 0.5, anchor.1 as f64, anchor.2 as f64 + 0.5],
            Orient::Axes([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
        )
    };
    Some(Spec {
        key: (animal.id, 0),
        model,
        pos,
        orient,
        palette: [style.wood, style.crown, style.heart].map(|base| PaletteEntry { base, emit: None }).to_vec(),
        pose: None,
        clips: Vec::new(),
        aim: None,
    })
}

/// A rider drawn as its lineage's baked rider model ([`animal::rider_cells`]) at `at` (its
/// host's feet lifted by `rider_lift`), facing `heading`, painted as a founder's model is
/// (`animal::model_colours`). Under the animal's body key, so its drop-off to the free
/// juvenile's model is the track's model-swap fade.
fn larva_spec(a: &Animal, lib: &ModelLibrary, at: [f64; 3], heading: f64, models: &mut FigureModels, flash: f32, cond: f32, emission: bool) -> Option<Spec> {
    let cells = animal::rider_cells(lib, a)?;
    let founder = a.founder?;
    let model = models.intern(hash_of(&(cells.as_ptr() as usize, cells.len(), None::<(usize, usize)>)), || baked(cells, None, None))?;
    let palette = models
        .info(model)
        .paints
        .iter()
        .map(|p| match *p {
            Paint::Coat { material, band, accent } => {
                let (style, emit) = animal::model_colours(founder, material, band, accent, cond, flash);
                PaletteEntry { base: style.wood, emit: emit.filter(|_| emission).map(srgb_linear) }
            }
            Paint::Style | Paint::Flat => PaletteEntry::default(),
        })
        .collect();
    Some(Spec { key: (a.id, 0), model, pos: at, orient: Orient::Ground(heading), palette, pose: None, clips: Vec::new(), aim: None })
}

/// Every animal of `fauna` as figures, after [`Animals::rebuild_without_living`] moved the
/// pose and flash memory on to this tick. `lib` is the baked models (or `None` for the
/// dev-mode glyphs); `cells_of` a capture's own cells for some animals, by id, in place of
/// their baked model (empty but for the FEED-RIG flipbook arm).
pub fn specs(
    animals: &Animals,
    view: &VoxelView<'_>,
    fauna: FaunaView<'_>,
    lib: Option<&ModelLibrary>,
    cells_of: &FxHashMap<u64, Arc<Vec<ModelCell>>>,
    models: &mut FigureModels,
    out: &mut Vec<Spec>,
) {
    out.clear();
    let v = view.config.voxel_m;
    if !(v > 0.0) {
        return;
    }
    let lib = lib.filter(|l| l.serves(v));
    let emission = animals.emission_on();
    for a in fauna.animals {
        // COLONY C1: a colony is undrawn (colony plan §8): no figure and no glyph.
        if !a.pose.is_finite() || cubarium_voxel_fauna::anchored(a) {
            continue;
        }
        let flash_level = animals.flash_level(a);
        let flash = animals.flash_amount(flash_level);
        // GLOW-EASE round 3: the condition its colours show, eased (continuous here: a
        // figure's palette is its own).
        let cond = animals.condition_of(a);
        // A rider on its host's back: its own box, at the host's place, lifted.
        if let Some(hold) = a.attached {
            let (Some(host), Some(lift)) = (fauna.animal(hold.host), animal::rider_lift(&fauna, hold.host, v)) else {
                continue;
            };
            let mut at = feet(host, v);
            at[1] += f64::from(lift);
            // Its baked larva, where the library has one: on the host's centre line, facing
            // the host's heading, in its lineage's coat. Else the glyph.
            if let Some(s) = lib.and_then(|lib| larva_spec(a, lib, at, host.pose.heading_rad, models, flash, cond, emission)) {
                out.push(s);
                continue;
            }
            if let Some(mut s) = glyph_spec(a, &fauna, v, at, models, flash, cond) {
                if let Orient::Ground(_) = s.orient {
                    s.orient = Orient::Ground(host.pose.heading_rad);
                    s.pos = at;
                }
                out.push(s);
            }
            continue;
        }
        let at = feet(a, v);
        let baked_cells = cells_of
            .get(&a.id)
            .map(|c| c.as_slice())
            .or_else(|| lib.and_then(|lib| animal::model_cells(lib, fauna.config, a)));
        let (Some(cells), Some(founder)) = (baked_cells, a.founder) else {
            if let Some(s) = glyph_spec(a, &fauna, v, at, models, flash, cond) {
                out.push(s);
            }
            continue;
        };
        let ground = a.mobility.climb.is_none();
        let asleep = animals.sleep_weight(a).filter(|_| ground);
        let idling = animals.idle_weight(a).filter(|_| ground);
        let hunkering = animals.hunker_weight(a).filter(|_| ground);
        // Its rig, when the model it wears in its mode has one (the founder's own, or a
        // pose model's: the seedporter's perched `seedporter-stand`) and these are that
        // model's bin's cells, and it stands on the ground (FEED-RIG, FEED-ROLLOUT).
        let rigged = lib.filter(|_| ground).and_then(|lib| {
            let (r, model) = lib.rig_in_mode(founder, a.mobility.mode)?;
            let bin = model.bins.iter().position(|b| std::ptr::eq(b.cells.as_ptr(), cells.as_ptr()))?;
            (bin < r.bins.len()).then(|| (r.clone(), bin))
        });
        let mut rig_states = rigged.as_ref().map_or_else(RigStates::default, |(r, _)| RigStates::of(r));
        // The bellwing's cut cells sink below a ground plane. A perch has no such
        // plane around it: keep its class pose there, and while flying (RIG-STATES).
        if founder == Founder::Bellwing && a.mobility.mode != MobilityMode::Ground {
            rig_states.asleep = false;
        }
        // The class path's hunker classes its cells toward the baked hunker; a rig drawn
        // with a hunker clip plays it instead (RIG-STATES), on the standing classes.
        let toward = hunkering
            .filter(|_| !(rig_states.hunker && models.rig_drawn()))
            .and(lib)
            .and_then(|lib| animal::hunker_cells(lib, fauna.config, a));
        let key = hash_of(&(
            cells.as_ptr() as usize,
            cells.len(),
            toward.map(|t| (t.as_ptr() as usize, t.len())),
        ));
        let Some(model) = models.intern_rigged(key, rigged.clone(), || {
            baked(cells, toward, rigged.as_ref().map(|(r, b)| (&**r, *b)))
        }) else {
            continue;
        };
        let info = models.info(model);
        let palette = info
            .paints
            .iter()
            .map(|p| match *p {
                Paint::Coat { material, band, accent } => {
                    let (style, emit) = animal::model_colours(founder, material, band, accent, cond, flash);
                    PaletteEntry {
                        base: style.wood,
                        emit: emit.filter(|_| emission).map(srgb_linear),
                    }
                }
                Paint::Style | Paint::Flat => PaletteEntry::default(),
            })
            .collect();
        let pose = (asleep.is_some() || idling.is_some() || hunkering.is_some()).then(|| {
            let (sw, sr) = asleep.unwrap_or((0.0, 0.0));
            let (iw, ir) = idling.unwrap_or((0.0, 0.0));
            let (hw, hr) = hunkering.unwrap_or((0.0, 0.0));
            let settles = asleep.is_some() || hunkering.is_some();
            let body = PoseEntry {
                sleep: sw,
                sleep_rate: sr,
                drop: if settles { info.drop as f32 } else { 0.0 },
                sleep_phase: if asleep.is_some() { sleep::phase(a.id) } else { 0.0 },
                idle: iw,
                idle_rate: ir,
                idle_phase: if idling.is_some() { idle::phase(a.id) } else { 0.0 },
                head: HeadMove::NONE,
                hunker: hw,
                hunker_rate: hr,
            };
            let head = idling
                .filter(|_| idle::moves_head(founder))
                .and_then(|_| idle::move_near(a.id, view.tick, DT, &animals.idle_actions().of(founder)))
                .filter(|m| animals.idle_full_at(a, m.start_tick))
                .map(|m| PoseEntry { head: m.relative_to(view.tick), ..body });
            PoseSpec {
                tick: view.tick,
                body,
                head,
                sleep: sleep::breath(view.tick, DT),
                idle: idle::breath(view.tick, DT),
                rig: rig_states,
            }
        });
        let orient = match a.mobility.climb {
            Some(climb) => {
                let (tx, tz) = super::animal::wall_toward(&climb);
                let fy = if climb.ascending { 1.0 } else { -1.0 };
                let (ux, uz) = (-f64::from(tx), -f64::from(tz));
                Orient::Axes([[0.0, fy, 0.0], [ux, 0.0, uz], [fy * uz, 0.0, -fy * ux]])
            }
            None => Orient::Ground(a.pose.heading_rad),
        };
        // On a wall the anchor is the face's plane at the feet: the stamp's anchor cell, its
        // back half a voxel out of the face.
        let pos = match orient {
            Orient::Axes(ax) if a.mobility.climb.is_some() => {
                [at[0] - 0.5 * ax[1][0], at[1] + 0.5, at[2] - 0.5 * ax[1][2]]
            }
            _ => at,
        };
        // Its rig's clips, each by the state it plays in (FEED-ROLLOUT, RIG-STATES): feeding
        // while it crops, the rest while it sleeps, idle while it idles, the hunker while it
        // is hunkered, each with that state's eased weight; a state the renderer keeps no
        // weight for has none.
        let mut clips = rigged.as_ref().map_or_else(Vec::new, |(r, _)| {
            r.clips
                .iter()
                .enumerate()
                // one per state: an aimed state's other clips are blended in by the aim
                .filter(|(c, clip)| clip.mode != rig::ClipMode::Action && r.clip(&clip.state) == Some(*c))
                .filter_map(|(c, clip)| {
                    let (weight, rate) = match clip.state.as_str() {
                        "cropping" => animals.feed_weight(a),
                        "asleep" => asleep.filter(|_| rig_states.asleep),
                        "idle" => idling,
                        "hunker" => hunkering,
                        _ => None,
                    }?;
                    let phase_s = match clip.mode {
                        rig::ClipMode::Loop => rig::phase_offset_s(a.id, r.loop_s(c)),
                        rig::ClipMode::Track | rig::ClipMode::Action => 0.0,
                    };
                    Some(ClipSpec { clip: c as u8, tick: view.tick, weight, rate, phase_s, action: None })
                })
                .collect()
        });
        // Its idle actions (RIG-STATES round 5, `idle`): while it idles, those of its
        // schedule near this tick that started with its idle weight full, each its
        // scheduled variant, at the idle's weight.
        if let (Some((r, _)), Some((weight, rate))) = (&rigged, idling) {
            let actions = r.actions();
            if !actions.is_empty() {
                let knobs = animals.idle_actions().of(founder);
                let kinds: Vec<idle::Kind> = actions
                    .iter()
                    .map(|x| idle::Kind { weight: knobs.weight(&x.name), variants: x.clips.len(), length_s: x.length_s })
                    .collect();
                for s in idle::near(a.id, view.tick, DT, knobs.apart_s, &kinds) {
                    if !animals.idle_full_at(a, s.start_tick) {
                        continue;
                    }
                    let c = actions[s.kind].clips[s.variant];
                    let ticks = (r.action_s(c) / DT).round() as i64;
                    clips.push(ClipSpec {
                        clip: c as u8,
                        tick: view.tick,
                        weight,
                        rate,
                        phase_s: 0.0,
                        action: Some((s.start_tick, ticks)),
                    });
                }
            }
        }
        // Where its aimed clips reach: its last bite, eased (FEED-ROLLOUT round 2).
        let aim = rigged
            .as_ref()
            .filter(|(r, b)| r.bins.get(*b).is_some_and(|b| b.aims.iter().any(Option::is_some)))
            .and_then(|_| animals.aim(a, view.tick));
        let body = Spec { key: (a.id, 0), model, pos, orient, palette, pose, clips, aim };
        if founder == Founder::Lanternjaw
            && let Some(l) = lure_spec(a, &fauna, v, &body, models, emission)
        {
            out.push(l);
        }
        out.push(body);
    }
}

/// The figure keys of dead bodies: a body's record id (its dead animal's) with this bit set,
/// so a dead body's figure is never its living animal's, which fades out as it fades in, and
/// no fine model or pick of a living animal follows it.
pub const REMAINS_KEY: u64 = 1 << 62;

/// Whether figure id `id` is a dead body's ([`REMAINS_KEY`]), not a living animal's. A pick
/// names animals only: a dead body is never picked, as its stamped cells never were (they
/// carry no owner), and a pick passes through it.
pub fn is_remains(id: u64) -> bool {
    id & REMAINS_KEY != 0
}

/// **Every dead body of `fauna` as a figure** (REMAINS-MODEL, [`super::remains_model`]),
/// appended to `out`: its lineage's own model lying on its side, its colours faded by `look`
/// with its decay. A body's model is interned exactly as a living body's of its lineage and
/// size on the ground (the same cells, rig and key), so a dead body adds one figure and its
/// palette, and no model cells while a living one of its size is drawn too. At its rest pose:
/// no clips, no settle, no breath. A lineage without a baked model (the colonist) lies as the
/// glyph body a living one is drawn as. A body with no lineage is not drawn; nor without a
/// library (`lib` `None`, the dev-mode glyphs).
pub fn remains_specs(
    fauna: &FaunaView<'_>,
    lib: Option<&ModelLibrary>,
    voxel_m: f64,
    look: &super::remains_look::RemainsLook,
    emission: bool,
    models: &mut FigureModels,
    out: &mut Vec<Spec>,
) {
    use super::remains_model;
    let Some(lib) = lib.filter(|l| voxel_m > 0.0 && l.serves(voxel_m)) else { return };
    for r in fauna.remains {
        let Some(founder) = r.lineage.filter(|&f| f != Founder::Colony) else { continue };
        if !(r.pose.x.is_finite() && r.pose.z.is_finite() && r.pose.heading_rad.is_finite()) {
            continue;
        }
        let decay = remains_model::decay(r, fauna.config);
        let scale = look.scale(decay);
        let (model, offsets, palette) = match remains_model::body_cells(lib, fauna.config, r) {
            Some((_, cells)) => {
                // Interned as the living ground model is in `specs` (no hunker): its rig too,
                // so the two share one model whichever is drawn first.
                let rigged = lib.rig_in_mode(founder, MobilityMode::Ground).and_then(|(rig, model)| {
                    let bin = model.bins.iter().position(|b| std::ptr::eq(b.cells.as_ptr(), cells.as_ptr()))?;
                    (bin < rig.bins.len()).then(|| (rig.clone(), bin))
                });
                let key = hash_of(&(cells.as_ptr() as usize, cells.len(), None::<(usize, usize)>));
                let Some(model) = models.intern_rigged(key, rigged.clone(), || {
                    baked(cells, None, rigged.as_ref().map(|(r, b)| (&**r, *b)))
                }) else {
                    continue;
                };
                let palette = models
                    .info(model)
                    .paints
                    .iter()
                    .map(|p| match *p {
                        Paint::Coat { material, band, accent } => {
                            let (style, emit) = animal::model_colours(founder, material, band, accent, 0.0, 0.0);
                            let emit = emit.filter(|_| emission).map(srgb_linear);
                            let (base, emit) = remains_model::colours(look, decay, style.wood, emit);
                            PaletteEntry { base, emit }
                        }
                        Paint::Style | Paint::Flat => PaletteEntry::default(),
                    })
                    .collect();
                (model, cells.iter().map(|c| c.offset).collect::<Vec<_>>(), palette)
            }
            None => {
                // A lineage without a baked model: its glyph body, as `glyph_spec` draws a
                // living one, in its glyph colours.
                let cells: Vec<Cell> = remains_model::glyph_box(fauna.config, founder, r.body, r.pose.heading_rad, voxel_m)
                    .into_iter()
                    .map(|(offset, part)| Cell {
                        offset,
                        paint: Paint::Style,
                        class: CLASS_NONE,
                        head: matches!(part, AnimalPart::Head { .. }),
                        glyph: appearance::animal_glyph(part).0,
                        bone: 0,
                    })
                    .collect();
                let offsets: Vec<[i32; 3]> = cells.iter().map(|c| c.offset).collect();
                let key = hash_of(&cells.iter().map(|c| (c.offset, c.glyph)).collect::<Vec<_>>());
                let Some(model) = models.intern(key, || (cells, 0)) else { continue };
                let style = animal::founder_glyph_style(founder, 0.0, false);
                let palette = [style.wood, style.crown, style.heart]
                    .map(|c| PaletteEntry { base: look.colour(c, decay), emit: None })
                    .to_vec();
                (model, offsets, palette)
            }
        };
        out.push(Spec {
            key: (REMAINS_KEY | r.id, 0),
            model,
            pos: remains_model::anchor(&offsets, r, voxel_m, scale),
            orient: Orient::Axes(remains_model::axes(r.pose.heading_rad, scale)),
            palette,
            pose: None,
            clips: Vec::new(),
            aim: None,
        });
    }
}

/// The emitting cells of a tick's figures and their colours (linear): the glow volume's
/// share of the animals.
pub fn emitters(models: &FigureModels, specs: &[Spec], width: u32, height: u32, depth: u32) -> Vec<((u32, u32, u32), [f32; 3])> {
    emitters_in(models, specs, width, height, depth, false)
}

/// [`emitters`] in a world that wraps in z too (`wrap_z`, a torus, WRAP-RENDER): a cell past
/// either end of the depth wraps round it.
pub fn emitters_in(models: &FigureModels, specs: &[Spec], width: u32, height: u32, depth: u32, wrap_z: bool) -> Vec<((u32, u32, u32), [f32; 3])> {
    let mut out = Vec::new();
    for s in specs {
        if s.palette.iter().all(|p| p.emit.is_none()) {
            continue;
        }
        let info = models.info(s.model);
        let ax = s.orient.axes();
        for v in &models.voxels[info.first as usize..(info.first + info.count) as usize] {
            let Some(e) = s.palette.get(usize::from(v.palette())).and_then(|p| p.emit) else { continue };
            let o = v.offset().map(f64::from);
            let local = [o[0], o[1] + 0.5, o[2]];
            let w = [0, 1, 2].map(|i| s.pos[i] + ax[0][i] * local[0] + ax[1][i] * local[1] + ax[2][i] * local[2]);
            let (y, mut z) = (w[1].floor(), w[2].floor());
            if wrap_z {
                z = z.rem_euclid(f64::from(depth.max(1)));
            }
            if y < 0.0 || z < 0.0 || y >= f64::from(height) || z >= f64::from(depth) {
                continue;
            }
            let x = (w[0].floor() as i64).rem_euclid(i64::from(width)) as u32;
            out.push(((x, y as u32, z as u32), e));
        }
    }
    out
}

// --- between ticks ------------------------------------------------------------------------

/// A rotation as a unit quaternion `[w, x, y, z]`.
type Quat = [f64; 4];

fn quat_of(m: [[f64; 3]; 3]) -> Quat {
    // m[c] is column c (the model's axis c in the world): element (row r, col c) = m[c][r].
    let e = |r: usize, c: usize| m[c][r];
    let tr = e(0, 0) + e(1, 1) + e(2, 2);
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [0.25 * s, (e(2, 1) - e(1, 2)) / s, (e(0, 2) - e(2, 0)) / s, (e(1, 0) - e(0, 1)) / s]
    } else if e(0, 0) > e(1, 1) && e(0, 0) > e(2, 2) {
        let s = (1.0 + e(0, 0) - e(1, 1) - e(2, 2)).sqrt() * 2.0;
        [(e(2, 1) - e(1, 2)) / s, 0.25 * s, (e(0, 1) + e(1, 0)) / s, (e(0, 2) + e(2, 0)) / s]
    } else if e(1, 1) > e(2, 2) {
        let s = (1.0 + e(1, 1) - e(0, 0) - e(2, 2)).sqrt() * 2.0;
        [(e(0, 2) - e(2, 0)) / s, (e(0, 1) + e(1, 0)) / s, 0.25 * s, (e(1, 2) + e(2, 1)) / s]
    } else {
        let s = (1.0 + e(2, 2) - e(0, 0) - e(1, 1)).sqrt() * 2.0;
        [(e(1, 0) - e(0, 1)) / s, (e(0, 2) + e(2, 0)) / s, (e(1, 2) + e(2, 1)) / s, 0.25 * s]
    };
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    q.map(|v| v / n)
}

fn axes_of(q: Quat) -> [[f64; 3]; 3] {
    let [w, x, y, z] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)],
        [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)],
        [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

fn slerp(a: Quat, b: Quat, t: f64) -> Quat {
    let mut d: f64 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
    let b = if d < 0.0 {
        d = -d;
        b.map(|v| -v)
    } else {
        b
    };
    if d > 0.9995 {
        let q: Quat = [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * t);
        let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
        return q.map(|v| v / n);
    }
    let th = d.clamp(-1.0, 1.0).acos();
    let (sa, sb) = (((1.0 - t) * th).sin() / th.sin(), (t * th).sin() / th.sin());
    [0, 1, 2, 3].map(|i| a[i] * sa + b[i] * sb)
}

/// The shortest way from `a` to `b` round a ring of `width`, voxels.
fn ring_delta(a: f64, b: f64, width: f64) -> f64 {
    let d = b - a;
    if width > 0.0 { d - width * (d / width).round() } else { d }
}

/// A move between two ticks longer than this, voxels, is a jump (a world reloaded, a
/// rider let go) and is drawn where it lands, not glided.
pub const JUMP_VOXELS: f64 = 6.0;

/// [`between_in`]'s position alone (no turn: no trig), the same numbers.
fn pos_between(a: &Spec, b: &Spec, u: f64, width: f64, depth: f64) -> [f64; 3] {
    let d = [ring_delta(a.pos[0], b.pos[0], width), b.pos[1] - a.pos[1], ring_delta(a.pos[2], b.pos[2], depth)];
    if (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > JUMP_VOXELS {
        return b.pos;
    }
    [0, 1, 2].map(|i| a.pos[i] + d[i] * u)
}

/// A model swap whose anchor moved further than this in one tick, voxels, glides there over
/// the swap's fade ([`FigureConfig::swap_s`]); a walk moves well under a voxel a tick.
pub const GLIDE_MIN_VOXELS: f64 = 1.0;

/// Where a figure is at `u` of the way from its last tick's spec `a` to this tick's `b`:
/// position along the short way round the ring, orientation along the shorter arc.
pub fn between(a: &Spec, b: &Spec, u: f64, width: f64) -> ([f64; 3], [[f64; 3]; 3]) {
    between_in(a, b, u, width, 0.0)
}

/// [`between`] round a torus too (WRAP-RENDER): `depth` the depth z wraps round, voxels (0:
/// a ring, z does not wrap). A position past the seam is left there (the passes draw it on
/// its lap).
pub fn between_in(a: &Spec, b: &Spec, u: f64, width: f64, depth: f64) -> ([f64; 3], [[f64; 3]; 3]) {
    let dx = ring_delta(a.pos[0], b.pos[0], width);
    let d = [dx, b.pos[1] - a.pos[1], ring_delta(a.pos[2], b.pos[2], depth)];
    if (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > JUMP_VOXELS {
        return (b.pos, b.orient.axes());
    }
    let pos = [0, 1, 2].map(|i| a.pos[i] + d[i] * u);
    let axes = match (a.orient, b.orient) {
        // A heading turns by the shorter way; so does a quaternion, but the angle keeps
        // the stamp's axes exact at quarter turns.
        (Orient::Ground(ha), Orient::Ground(hb)) => {
            let dh = ring_delta(ha, hb, std::f64::consts::TAU);
            Orient::Ground(ha + dh * u).axes()
        }
        (oa, ob) if oa == ob => oa.axes(),
        (oa, ob) => {
            // REMAINS-MODEL: a frame drawn at a scale (a shrinking dead body) keeps it: the
            // turn between unit frames, then the scale between the two.
            let (a, b) = (oa.axes(), ob.axes());
            let (sa, sb) = (frame_scale(a), frame_scale(b));
            let unit = |m: [[f64; 3]; 3], s: f64| if s > 0.0 && s != 1.0 { m.map(|c| c.map(|v| v / s)) } else { m };
            let turned = axes_of(slerp(quat_of(unit(a, sa)), quat_of(unit(b, sb)), u));
            let s = sa + (sb - sa) * u;
            if s > 0.0 && s != 1.0 { turned.map(|c| c.map(|v| v * s)) } else { turned }
        }
    };
    (pos, axes)
}

/// The scale of a frame whose axes are a rotation times one scale: its first axis's length.
fn frame_scale(m: [[f64; 3]; 3]) -> f64 {
    m[0].iter().map(|v| v * v).sum::<f64>().sqrt()
}

/// The cross-fade weight `t` seconds into a blend of `span` seconds: a smoothstep, so it
/// starts and ends with no speed; 1 for a span of 0.
pub fn blend_weight(t: f64, span: f64) -> f32 {
    if !(span > 0.0) {
        return 1.0;
    }
    let x = (t / span).clamp(0.0, 1.0);
    (x * x * (3.0 - 2.0 * x)) as f32
}

/// A heading's step in `steps` a turn.
pub fn heading_step(h: f64, steps: u32) -> i64 {
    let n = f64::from(steps.max(1));
    (h / std::f64::consts::TAU * n).round() as i64
}

fn step_heading(k: i64, steps: u32) -> f64 {
    k as f64 * std::f64::consts::TAU / f64::from(steps.max(1))
}

/// Where a figure turned `orient` stands on the world's voxel grid nearest `pos`: its
/// cells' boxes (each `[o − ½, o + ½]` across and `[o, o + 1]` up, in its own frame) at
/// whole voxels, as the stamp put them. Standing, the anchor goes to a voxel's middle
/// across and its floor up, whatever the heading (it turns about that point); on a wall
/// (a quarter-turned frame) the box of its anchor cell goes to whole voxels.
pub fn on_grid(pos: [f64; 3], orient: Orient) -> [f64; 3] {
    let corner = match orient {
        Orient::Ground(_) => [-0.5, 0.0, -0.5],
        Orient::Axes(ax) => {
            let lo = [-0.5, 0.0, -0.5];
            [0, 1, 2].map(|i| {
                let c: f64 = (0..3).map(|k| ax[k][i] * lo[k]).sum();
                (c * 2.0).round() * 0.5
            })
        }
    };
    [0, 1, 2].map(|i| (pos[i] + corner[i]).round() - corner[i])
}

#[derive(Clone, Debug)]
struct Live {
    /// POSE-PAR: its key (the track holds the live figures in slots, [`FigureTrack::live`]).
    key: (u64, u8),
    /// POSE-PAR: in the tick being pushed ([`FigureTrack::push_roster`]'s mark).
    seen: bool,
    /// When it was first drawn, sim seconds; `None` for one there from the start.
    born: Option<f64>,
    model: ModelId,
    /// A swap under way: the model and colours it left, and when.
    swap: Option<(ModelId, Vec<PaletteEntry>, f64)>,
    /// A swap that moved the anchor more than [`GLIDE_MIN_VOXELS`] in one tick (a rider
    /// letting go of its host): where it was drawn, and when. It glides from there over the
    /// swap's fade instead of hopping within the tick.
    glide: Option<([f64; 3], f64)>,
    /// Turn steps: the step drawn, the one it left and when.
    step: Option<(i64, i64, f64)>,
    /// Gone from the newest tick since then: it fades out from `last`.
    gone: Option<f64>,
    drawn: bool,
    awaiting_departure_frame: bool,
    last: Spec,
}

pub(crate) struct RosterChange {
    pub at: f64,
    pub still: bool,
    pub reset: bool,
}

#[derive(Clone, Debug)]
struct Snap {
    tick: u64,
    specs: Vec<Spec>,
    index: FxHashMap<(u64, u8), usize>,
}

/// The figures between ticks: the two newest ticks' specs, and each figure's fades.
#[derive(Clone, Debug, Default)]
pub struct FigureTrack {
    cfg: FigureConfig,
    width: f64,
    /// WRAP-RENDER: the depth a torus wraps round, voxels (0 on a ring: z does not wrap).
    depth: f64,
    prev: Option<Snap>,
    cur: Option<Snap>,
    /// POSE-PAR: the live figures, in slots (in no order: a figure that leaves takes the
    /// last one's place), and each key's slot.
    live: Vec<Live>,
    slots: FxHashMap<(u64, u8), u32>,
    /// PIC-COST: every live figure's key in key order, with its slot (POSE-PAR) and its place
    /// in the newest tick's specs and in the one before: what [`FigureTrack::frame`] walks
    /// every picture, made again only when a tick's figures come
    /// ([`FigureTrack::push_roster`]) instead of every picture: no lookup a figure.
    order: Vec<Walked>,
    /// POSE-PAR: each part of the walk's lists, kept from picture to picture (their room).
    outs: Vec<WalkOut>,
    /// PIC-COST: the last frame's figures, palette entries, bones and picks: the next frame's
    /// lists start that big instead of growing (and copying) from nothing.
    sizes: [usize; 3],
    /// PIC-COST: what the next frame can show ([`FigureTrack::keep`]), taken by it.
    keep: Option<FigureKeep>,
    /// PIC-COST: the clock of the last frame: a frame at the same clock (a paused world) poses
    /// every figure, so a camera moving over a still world never changes the figures drawn.
    last_t: Option<f64>,
    /// PIC-COST: the figures the last frame left unposed, each animal's id and place.
    unposed: Vec<(u64, [f32; 3])>,
    /// POSE-FAR: [`FigureTrack::keep_when_still`].
    keep_still: bool,
}

/// PIC-COST: **what a picture can show of the animals**: the ground each drawn copy of the
/// world shows, and the light their shadows come from. A frame given one
/// ([`FigureTrack::keep`]) poses only the figures that can be in view or shade what is, and the
/// animals in `always`; the others get no tile and no pick, only their place
/// ([`FigureTrack::unposed`]). Conservative: keeping one that is not seen costs a pose;
/// dropping one that is would be a hole in the picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FigureKeep {
    /// Each drawn copy's ground in view, x and z ranges (voxels, unwrapped): every point the
    /// picture draws has its x and z inside one (`mesh_core::lap_grounds`).
    pub grounds: Vec<([f64; 2], [f64; 2])>,
    /// The world's height, voxels: what the light falls on stands in `0..height`.
    pub height: f64,
    /// Toward the light that casts the animals' shadows (unit: the sun's, or the moon's).
    pub toward: [f64; 3],
    /// Voxels added to every body's own reach (its tile's sphere): rig moves, a fine model
    /// larger than the figure, the light's drift since it was read.
    pub margin: f64,
    /// Animals posed wherever they are (the followed one, the highlighted one).
    pub always: Vec<u64>,
    /// POSE-FAR: how big a body is drawn, and the least that is posed (`None`: any size).
    pub sight: Option<FigureSight>,
}

/// POSE-FAR: **where the picture looks and how many pixels a body spans in it**: a copy of a
/// body whose sphere (widened by the keep's margin) lies wholly outside one of the view's side
/// or near planes, where the picture draws it (lowered by HORIZON's bend), is not in view, nor
/// is a shadow whose whole fall from its caster lies so; a body whose every copy in view is
/// smaller than [`FigureSight::min_px`] across (its sphere's diameter at its nearest point) is
/// too small for the life pass to show, so it is not posed (nor drawn), and one whose shadow is
/// smaller than [`FigureSight::shadow_min_px`] is not posed for its shadow.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FigureSight {
    /// The view's side and near planes as the picture draws the world: `[a, b, c, d]` with
    /// `(a, b, c)` unit and `a x + b y + c z + d >= 0` inside. Empty: no plane test.
    pub planes: Vec<[f64; 4]>,
    /// HORIZON's bend, `[at x, at z, k, flat]`: a point `g` voxels over the ground from `at` is
    /// drawn `k (g - flat)^2` lower past `flat` (k 0: flat).
    pub bend: [f64; 4],
    /// The draw distance: nothing farther over the ground from the eye than this is drawn
    /// (the torus haze's full distance, `CoreView::haze_full`), voxels; 0: none.
    pub draw_distance: f64,
    /// The eye (a parallel view: any point on its ray plane), voxels.
    pub eye: [f64; 3],
    /// The view's forward axis (unit): view depth is `forward . (p - eye)`.
    pub forward: [f64; 3],
    /// A perspective view: the pixels a voxel spans at a view depth of one voxel (0: parallel).
    pub focal_px: f64,
    /// A parallel view: the pixels a voxel spans everywhere (0: perspective).
    pub flat_px: f64,
    /// The least diameter, pixels, a body is posed at (`[figures] pose_min_px`).
    pub min_px: f64,
    /// The least diameter, pixels, a body's shadow keeps it posed at (`[figures]
    /// shadow_min_px`).
    pub shadow_min_px: f64,
}

impl FigureSight {
    /// The diameter, pixels, of a body `body` voxels round whose sphere's nearest point is
    /// `reach` voxels in front of `c` (infinite at or behind the eye: always kept).
    pub fn px(&self, c: [f64; 3], reach: f64, body: f64) -> f64 {
        if self.flat_px > 0.0 {
            return 2.0 * body * self.flat_px;
        }
        let depth = (0..3).map(|i| self.forward[i] * (c[i] - self.eye[i])).sum::<f64>() - reach;
        if depth <= 1.0e-3 { f64::INFINITY } else { 2.0 * body * self.focal_px / depth }
    }

    /// Where the picture draws world point `p`: lowered by the bend.
    pub fn drawn(&self, p: [f64; 3]) -> [f64; 3] {
        let [ax, az, k, flat] = self.bend;
        if !(k > 0.0) {
            return p;
        }
        let e = ((p[0] - ax).hypot(p[2] - az) - flat).max(0.0);
        [p[0], p[1] - k * e * e, p[2]]
    }

    /// How far drawn point `q` is inside `plane` (negative: outside), voxels.
    fn inside(plane: &[f64; 4], q: [f64; 3]) -> f64 {
        plane[0] * q[0] + plane[1] * q[1] + plane[2] * q[2] + plane[3]
    }

    /// Whether a sphere `r` round world point `c` can be in the picture.
    pub fn sees(&self, c: [f64; 3], r: f64) -> bool {
        self.within_reach(c, c, r) && {
            let q = self.drawn(c);
            self.planes.iter().all(|pl| Self::inside(pl, q) >= -r)
        }
    }

    /// Whether anything within `r` of the segment from world point `a` to `b` can be in the
    /// picture (conservative: unless both ends are outside one plane).
    pub fn sees_between(&self, a: [f64; 3], b: [f64; 3], r: f64) -> bool {
        self.within_reach(a, b, r) && {
            let (qa, qb) = (self.drawn(a), self.drawn(b));
            self.planes.iter().all(|pl| Self::inside(pl, qa) >= -r || Self::inside(pl, qb) >= -r)
        }
    }

    /// Whether the segment `a..b` (a point when they are equal) comes within the draw distance
    /// and `r` of the eye over the ground.
    fn within_reach(&self, a: [f64; 3], b: [f64; 3], r: f64) -> bool {
        if !(self.draw_distance > 0.0) {
            return true;
        }
        let (e, d) = ([a[0] - self.eye[0], a[2] - self.eye[2]], [b[0] - a[0], b[2] - a[2]]);
        let len2 = d[0] * d[0] + d[1] * d[1];
        let u = if len2 > 0.0 { (-(e[0] * d[0] + e[1] * d[1]) / len2).clamp(0.0, 1.0) } else { 0.0 };
        (e[0] + u * d[0]).hypot(e[1] + u * d[1]) - r < self.draw_distance
    }
}

impl FigureKeep {
    /// [`FigureKeep::margin`]'s value in the app: more than the life pass's own cull margin
    /// (16 voxels) round a tile's sphere.
    pub const MARGIN: f64 = 24.0;
    /// A light at or under this height (the y of the unit vector toward it) casts no animal
    /// shadow here: the horizon. DUSK-SHADOWS: the sun passes draw a sun's shadows however low
    /// it stands (they had a cut-off at 0.08), so a body is kept for its long low shadow too.
    pub const LOW_LIGHT: f64 = 0.0;

    /// Whether a body centred at `c` that reaches `r` voxels round it, on any copy of a world
    /// `width` round in x and (`depth > 0`, a torus) `depth` round in z, can be in view or cast
    /// a shadow onto anything in view; with a [`FigureSight`], only one that `body` voxels
    /// round (its sphere's radius) spans at least `min_px` in a copy in view, or whose shadow
    /// spans at least `shadow_min_px`.
    pub fn keeps(&self, c: [f64; 3], r: f64, body: f64, width: f64, depth: f64) -> bool {
        let (min, shadow_min) = self.sight.as_ref().map_or((0.0, 0.0), |s| (s.min_px, s.shadow_min_px));
        if self.view_best(c, r, body, width, depth, min).is_some_and(|px| px >= min) {
            return true;
        }
        self.shadow_best(c, r, body, width, depth, shadow_min).is_some_and(|px| px >= shadow_min)
    }

    /// POSE-FAR: the most pixels across (infinite without a [`FigureSight`]) the body spans in
    /// any copy that can be in view ([`Self::keeps`]' terms); `None`: no copy can be.
    pub fn view_px(&self, c: [f64; 3], r: f64, body: f64, width: f64, depth: f64) -> Option<f64> {
        self.view_best(c, r, body, width, depth, f64::INFINITY)
    }

    /// [`Self::view_px`], ending at the first copy that spans `enough`.
    fn view_best(&self, c: [f64; 3], r: f64, body: f64, width: f64, depth: f64, enough: f64) -> Option<f64> {
        let rm = r + self.margin;
        let mut best: Option<f64> = None;
        for &([x0, x1], [z0, z1]) in &self.grounds {
            for x in copies(c[0], x0 - rm, x1 + rm, width) {
                for z in copies(c[2], z0 - rm, z1 + rm, depth) {
                    let p = [x, c[1], z];
                    if self.sight.as_ref().is_some_and(|s| !s.sees(p, rm)) {
                        continue;
                    }
                    let px = self.sight.as_ref().map_or(f64::INFINITY, |s| s.px(p, r, body));
                    best = Some(best.map_or(px, |b| b.max(px)));
                    if px >= enough {
                        return best;
                    }
                }
            }
        }
        best
    }

    /// POSE-FAR: the most pixels across (infinite without a [`FigureSight`]) the body's shadow
    /// can span on anything in view, from any copy; `None`: none falls there (or the light is
    /// too low to cast).
    pub fn shadow_px(&self, c: [f64; 3], r: f64, body: f64, width: f64, depth: f64) -> Option<f64> {
        self.shadow_best(c, r, body, width, depth, f64::INFINITY)
    }

    /// [`Self::shadow_px`], ending at the first copy whose shadow spans `enough`.
    fn shadow_best(&self, c: [f64; 3], r: f64, body: f64, width: f64, depth: f64, enough: f64) -> Option<f64> {
        let t = self.toward;
        if !(t[1] > Self::LOW_LIGHT) {
            return None;
        }
        let rm = r + self.margin;
        // Along the light onto y = 0 (MODELS-SHADOW's footprint): a caster and every point it
        // shades meet there, on the same copy. What is in view, y in -margin..height + margin,
        // covers x - y a over its x range; the body's sphere, stretched by the slant.
        let (a, b) = (t[0] / t[1], t[2] / t[1]);
        let (y0, y1) = (-self.margin, self.height + self.margin);
        let span = |[lo, hi]: [f64; 2], s: f64| [lo - (y0 * s).max(y1 * s), hi - (y0 * s).min(y1 * s)];
        let (px, pz) = (c[0] - c[1] * a, c[2] - c[1] * b);
        let (ex, ez) = (rm * (1.0 + a.abs()), rm * (1.0 + b.abs()));
        // The shadow lies on the light's line between the caster and its footprint: no nearer
        // the eye than the nearer of the two, and stretched by the slant.
        let stretch = 1.0 + a.abs().max(b.abs());
        let mut best: Option<f64> = None;
        for &(x, z) in &self.grounds {
            let ([x0, x1], [z0, z1]) = (span(x, a), span(z, b));
            for fx in copies(px, x0 - ex, x1 + ex, width) {
                for fz in copies(pz, z0 - ez, z1 + ez, depth) {
                    let caster = [c[0] + (fx - px), c[1], c[2] + (fz - pz)];
                    // Its fall: from the caster down the light to below the lowest ground.
                    let fall = (c[1] - y0).max(0.0);
                    let low = [caster[0] - fall * a, y0, caster[2] - fall * b];
                    // A sphere's shadow is a cylinder of its radius along the light.
                    if self.sight.as_ref().is_some_and(|s| !s.sees_between(caster, low, rm)) {
                        continue;
                    }
                    let size = self.sight.as_ref().map_or(f64::INFINITY, |s| {
                        s.px(caster, r, body * stretch).max(s.px([fx, 0.0, fz], r, body * stretch))
                    });
                    best = Some(best.map_or(size, |b| b.max(size)));
                    if size >= enough {
                        return best;
                    }
                }
            }
        }
        best
    }
}

/// POSE-FAR: `v` moved by whole periods into `lo..=hi`, each way it can be (a period of 0: `v`
/// itself, if it is inside).
fn copies(v: f64, lo: f64, hi: f64, period: f64) -> impl Iterator<Item = f64> {
    let first = if period > 0.0 { v + ((lo - v) / period).ceil() * period } else { v };
    let step = if period > 0.0 { period } else { f64::INFINITY };
    let first = if first >= lo { first } else { f64::INFINITY };
    // A ground is about a world's copy wide: a few copies at most.
    std::iter::successors(Some(first), move |&x| Some(x + step)).take(8).take_while(move |&x| x <= hi)
}

/// One figure as a frame draws it, for picking.
#[derive(Clone, Debug, PartialEq)]
pub struct PickFigure {
    pub id: u64,
    pub first: u32,
    pub count: u32,
    pub pos: [f32; 3],
    pub axes: [[f32; 3]; 3],
    /// A sphere round every cell (its tile's), in the model's frame.
    pub centre: [f32; 3],
    pub radius: f32,
}

impl FigureTrack {
    pub fn new(cfg: FigureConfig, width: u32) -> FigureTrack {
        FigureTrack { cfg, width: f64::from(width), ..FigureTrack::default() }
    }

    /// WRAP-RENDER: figures glide the short way round the depth too (`torus_depth`, a
    /// torus's), not across the world, when a move crosses the z seam.
    pub fn wrapping_z(mut self, torus_depth: Option<u32>) -> FigureTrack {
        self.depth = torus_depth.map_or(0.0, f64::from);
        self
    }

    /// The live settings it draws with.
    pub fn motion(&self) -> FigureMotion {
        self.cfg.motion()
    }

    /// Its `[figures]` settings.
    pub fn config(&self) -> &FigureConfig {
        &self.cfg
    }

    /// POSE-FAR, a development switch for captures (`CUBARIUM_FIGURE_KEEP_STILL`): a frame at
    /// the clock of the one before it (a paused world) poses only what its keep says too, so a
    /// paused picture shows what a running one leaves out.
    pub fn keep_when_still(&mut self, on: bool) {
        self.keep_still = on;
    }

    /// Draw with the live settings `m` from the next frame on. Returns whether they
    /// changed. Heading steps under way are dropped, so a figure turns at once to where
    /// the new mode puts it rather than finishing a blend of the old mode's.
    pub fn set_motion(&mut self, m: FigureMotion) -> bool {
        if self.cfg.motion() == m {
            return false;
        }
        self.cfg = self.cfg.with_motion(m);
        for l in &mut self.live {
            l.step = None;
        }
        true
    }

    /// A new tick's figures, seen at `now_s` (sim seconds of the frame clock).
    pub fn push(&mut self, tick: u64, specs: &[Spec], now_s: f64) {
        self.push_as(tick, specs, now_s, false);
    }

    /// [`FigureTrack::push`]; `still`: EDITOR-VANISH, the change since the last push was made
    /// with the world not running (an edit to a paused world), whose frame clock stands
    /// still: a figure that left is dropped at once and one that came is drawn whole at once,
    /// with no fade. A figure already fading out keeps its fade.
    pub fn push_as(&mut self, tick: u64, specs: &[Spec], now_s: f64, still: bool) {
        self.push_roster(tick, specs, now_s, still, false, |_| None);
    }

    pub(crate) fn push_poses(
        &mut self, tick: u64, specs: &[Spec], now_s: f64, still: bool,
        change: impl Fn((u64, u8)) -> Option<RosterChange>,
    ) {
        self.push_roster(tick, specs, now_s, still, true, change);
    }

    pub(crate) fn drawn_keys(&self) -> impl Iterator<Item = (u64, u8)> + '_ {
        self.live.iter().filter_map(|l| l.drawn.then_some(l.key))
    }

    /// PIC-COST: the next frame poses only what `keep` says it can show (`None`: every
    /// figure, as a frame without one does). Taken by that frame alone; a frame at the clock of
    /// the one before it poses every figure whatever it is given.
    pub fn keep(&mut self, keep: Option<FigureKeep>) {
        self.keep = keep;
    }

    /// PIC-COST: the figures the last frame left unposed ([`FigureTrack::keep`]): each
    /// animal's id and where it is at that frame's clock, the place a posed one's tile has.
    pub fn unposed(&self) -> &[(u64, [f32; 3])] {
        &self.unposed
    }

    fn push_roster(
        &mut self, tick: u64, specs: &[Spec], now_s: f64, still: bool, handoff: bool,
        change: impl Fn((u64, u8)) -> Option<RosterChange>,
    ) {
        if self.cur.as_ref().is_some_and(|c| tick < c.tick) {
            // Another world, or this one reloaded: nothing carries over.
            self.prev = None;
            self.cur = None;
            self.live.clear();
            self.slots.clear();
        }
        // A paused edit replaces the endpoint and keeps the preceding distinct tick.
        let replace = self.cur.as_ref().is_some_and(|c| c.tick == tick);
        let started = self.cur.is_some() || self.prev.is_some();
        let index = specs.iter().enumerate().map(|(i, s)| (s.key, i)).collect();
        let snap = Snap { tick, specs: specs.to_vec(), index };
        for l in &mut self.live {
            l.seen = false;
        }
        for s in specs {
            let arrival = change(s.key);
            let reset = arrival.as_ref().is_some_and(|a| a.reset);
            match self.slots.get(&s.key).map(|&i| i as usize) {
                Some(i) if !reset => {
                    let l = &mut self.live[i];
                    l.seen = true;
                    if l.gone.is_some() {
                        l.gone = None;
                        l.awaiting_departure_frame = false;
                    }
                    if arrival.as_ref().is_some_and(|a| a.still) {
                        l.born = None;
                    }
                    if l.glide.is_some_and(|(_, at)| now_s - at >= self.cfg.swap_s) {
                        l.glide = None;
                    }
                    if l.model != s.model {
                        l.swap = Some((l.model, l.last.palette.clone(), now_s));
                        l.model = s.model;
                        let (a, b) = (l.last.pos, s.pos);
                        let d = [ring_delta(a[0], b[0], self.width), b[1] - a[1], ring_delta(a[2], b[2], self.depth)];
                        if (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > GLIDE_MIN_VOXELS {
                            l.glide = Some((a, now_s));
                        }
                    }
                    l.last = s.clone();
                }
                slot => {
                    // New, or reset (dropped and come again: drawn afresh).
                    let (at, still) = arrival.map_or((now_s, still), |a| (a.at, a.still));
                    let fresh = Live {
                        key: s.key,
                        seen: true,
                        born: (started && !still).then_some(at),
                        model: s.model,
                        swap: None,
                        glide: None,
                        step: None,
                        gone: None,
                        drawn: false,
                        awaiting_departure_frame: false,
                        last: s.clone(),
                    };
                    match slot {
                        Some(i) => self.live[i] = fresh,
                        None => {
                            self.slots.insert(s.key, self.live.len() as u32);
                            self.live.push(fresh);
                        }
                    }
                }
            }
        }
        let fade = self.cfg.fade_s;
        let mut i = 0;
        while i < self.live.len() {
            let l = &mut self.live[i];
            if !l.seen {
                let departure = change(l.key);
                if l.gone.is_none() || departure.is_some() {
                    let (at, still) = departure.map_or((now_s, still), |d| (d.at, d.still));
                    if still || (handoff && !l.drawn) {
                        self.drop_slot(i);
                        continue;
                    }
                    l.gone = Some(at);
                    l.awaiting_departure_frame = handoff && fade > 0.0;
                }
            }
            let l = &self.live[i];
            if l.awaiting_departure_frame || l.gone.is_none_or(|g| now_s - g < fade) {
                i += 1;
            } else {
                self.drop_slot(i);
            }
        }
        if !replace {
            self.prev = self.cur.take();
        }
        self.cur = Some(snap);
        self.reorder();
    }

    /// POSE-PAR: drop the figure in slot `i`; the last slot's takes its place.
    fn drop_slot(&mut self, i: usize) {
        let gone = self.live.swap_remove(i);
        self.slots.remove(&gone.key);
        if let Some(moved) = self.live.get(i) {
            self.slots.insert(moved.key, i as u32);
        }
    }

    /// PIC-COST: [`FigureTrack::order`] for the live figures and the two ticks held.
    fn reorder(&mut self) {
        let at = |snap: &Option<Snap>, key| snap.as_ref().and_then(|s| s.index.get(&key).map(|&i| i as u32));
        self.order.clear();
        self.order.extend(self.live.iter().enumerate().map(|(slot, l)| Walked {
            key: l.key,
            slot: slot as u32,
            now: at(&self.cur, l.key),
            before: at(&self.prev, l.key),
        }));
        self.order.sort_unstable_by_key(|w| w.key);
    }

    /// The frame at clock `t` (ticks), `highlight` leaning that animal toward white by
    /// `mix`, from the models in `models`: what the model pass draws, and what a pick reads.
    pub fn frame(&mut self, t: f64, highlight: Option<(u64, f32)>, models: &FigureModels) -> (FigureFrame, Vec<PickFigure>) {
        self.frame_on(t, highlight, models, None, 1)
    }

    /// [`FigureTrack::frame`], POSE-PAR: the figures walked in `parts` runs of the key order
    /// at once on `pool` (on the calling thread without one), each figure read alone (its
    /// slot, the two ticks' specs, the models) and its lists written to its run's own; the
    /// runs' lists are joined in key order and the figures' own states (fades, turn steps)
    /// written after, so the frame is the same whatever the runs and the threads.
    pub fn frame_on(
        &mut self, t: f64, highlight: Option<(u64, f32)>, models: &FigureModels,
        pool: Option<&rayon::ThreadPool>, parts: usize,
    ) -> (FigureFrame, Vec<PickFigure>) {
        let stepped = self.cfg.movement == Movement::Stepped;
        let [figures_n, palette_n, bones_n] = self.sizes;
        let mut frame = FigureFrame {
            whole_pixels: stepped || !self.cfg.subpixel,
            supersample: self.cfg.supersample,
            figures: Vec::with_capacity(figures_n),
            palette: Vec::with_capacity(palette_n),
            bones: Vec::with_capacity(bones_n),
        };
        let mut picks = Vec::with_capacity(figures_n);
        // PIC-COST: a frame at the last one's clock poses everything (see `last_t`).
        let keep = self.keep.take().filter(|_| self.keep_still || self.last_t != Some(t));
        self.last_t = Some(t);
        self.unposed.clear();
        let Some(cur) = &self.cur else { return (frame, picks) };
        let now_s = t / f64::from(cubarium_voxel::TICK_HZ);
        let tc = cur.tick as f64;
        let (tp, u) = match &self.prev {
            Some(p) if cur.tick > p.tick => {
                let span = tc - p.tick as f64;
                (p.tick as f64, ((t - tc) / span).clamp(0.0, 1.0))
            }
            _ => (tc, 1.0),
        };
        let walk = Walk {
            cfg: &self.cfg,
            models,
            keep: keep.as_ref(),
            cur,
            prev: self.prev.as_ref(),
            u,
            now_s,
            td: tp + (tc - tp) * u,
            width: self.width,
            depth: self.depth,
            stepped,
            highlight,
        };
        // Runs of at least WALK_RUN figures; a run's lists start at its last picture's size.
        let parts = parts.clamp(1, self.order.len().div_ceil(WALK_RUN).max(1));
        let run = self.order.len().div_ceil(parts).max(1);
        if self.outs.len() < parts {
            self.outs.resize_with(parts, WalkOut::default);
        }
        let (live, order) = (&self.live, &self.order);
        let outs = &mut self.outs[..parts];
        let walk_run = |(k, out): (usize, &mut WalkOut)| {
            out.clear();
            for w in order.iter().skip(k * run).take(run) {
                let upd = walk.one(w, &live[w.slot as usize], out);
                out.upd.push((w.slot, upd));
            }
        };
        match pool {
            Some(pool) if parts > 1 => {
                use rayon::prelude::*;
                pool.install(|| outs.par_iter_mut().enumerate().with_max_len(1).for_each(walk_run));
            }
            _ => outs.iter_mut().enumerate().for_each(walk_run),
        }
        // Joined in key order: each run's palette and bones follow the runs before it. The
        // first run's lists become the frame's as they are (nothing to move along), and the
        // frame's empty ones (their room the last picture's) that run's for the next.
        for (k, out) in self.outs[..parts].iter_mut().enumerate() {
            if k == 0 {
                std::mem::swap(&mut frame.figures, &mut out.figures);
                std::mem::swap(&mut frame.palette, &mut out.palette);
                std::mem::swap(&mut frame.bones, &mut out.bones);
                std::mem::swap(&mut picks, &mut out.picks);
                std::mem::swap(&mut self.unposed, &mut out.unposed);
            }
            let (palette_at, bones_at) = (frame.palette.len() as u32, frame.bones.len() as u32);
            let moved = |mut tile: FigureTile| {
                tile.palette += palette_at;
                tile.bones = tile.bones.map(|(first, n)| (first + bones_at, n));
                tile
            };
            frame.figures.extend(out.figures.iter().map(|f| FigureInstance { a: moved(f.a), b: f.b.map(moved), ..*f }));
            frame.palette.extend_from_slice(&out.palette);
            frame.bones.extend_from_slice(&out.bones);
            picks.extend_from_slice(&out.picks);
            self.unposed.extend_from_slice(&out.unposed);
            for &(slot, upd) in &out.upd {
                let l = &mut self.live[slot as usize];
                l.gone = upd.gone;
                l.step = upd.step;
                l.awaiting_departure_frame = upd.awaiting;
                l.drawn = upd.drawn;
                if !upd.swap {
                    l.swap = None;
                }
            }
        }
        self.sizes = [frame.figures.len(), frame.palette.len(), frame.bones.len()];
        (frame, picks)
    }
}

/// POSE-PAR: the fewest figures a run of the walk takes ([`FigureTrack::frame_on`]): fewer
/// are not worth a thread.
const WALK_RUN: usize = 256;

/// POSE-PAR: one live figure in the walk's key order: its key, its slot, and its place in the
/// newest tick's specs and in the one before.
#[derive(Clone, Copy, Debug)]
struct Walked {
    key: (u64, u8),
    slot: u32,
    now: Option<u32>,
    before: Option<u32>,
}

/// POSE-PAR: a run of the walk's lists: what its figures draw (palette and bones from 0, moved
/// along when the runs are joined), their picks, the unposed, and each figure's own state.
#[derive(Clone, Debug, Default)]
struct WalkOut {
    figures: Vec<FigureInstance>,
    palette: Vec<PaletteEntry>,
    bones: Vec<rig::BoneRows>,
    picks: Vec<PickFigure>,
    unposed: Vec<(u64, [f32; 3])>,
    upd: Vec<(u32, LiveNow)>,
    /// One figure's bones and clips, reused.
    pose_bones: Vec<rig::BoneRows>,
    clip_ats: Vec<rig::ClipAt>,
}

impl WalkOut {
    fn clear(&mut self) {
        self.figures.clear();
        self.palette.clear();
        self.bones.clear();
        self.picks.clear();
        self.unposed.clear();
        self.upd.clear();
    }
}

/// POSE-PAR: a figure's own state after a picture, written to its slot once the walk is done.
#[derive(Clone, Copy, Debug)]
struct LiveNow {
    gone: Option<f64>,
    step: Option<(i64, i64, f64)>,
    awaiting: bool,
    drawn: bool,
    /// Its swap still under way (else it is dropped).
    swap: bool,
}

/// POSE-PAR: what every figure of a picture is walked with, read only.
struct Walk<'a> {
    cfg: &'a FigureConfig,
    models: &'a FigureModels,
    keep: Option<&'a FigureKeep>,
    cur: &'a Snap,
    prev: Option<&'a Snap>,
    /// Between the two ticks, 0..1, and the drawn time (ticks).
    u: f64,
    now_s: f64,
    td: f64,
    width: f64,
    depth: f64,
    stepped: bool,
    highlight: Option<(u64, f32)>,
}

impl Walk<'_> {
    /// Figure `w` (live as `l`) at this picture's clock into `out`: drawn, unposed or faded
    /// away; returns its own state after it.
    fn one(&self, w: &Walked, l: &Live, out: &mut WalkOut) -> LiveNow {
        let Walk { cfg, models, cur, u, now_s, td, width, depth, stepped, .. } = *self;
        let key = w.key;
        let mut st = LiveNow { gone: l.gone, step: l.step, awaiting: l.awaiting_departure_frame, drawn: l.drawn, swap: l.swap.is_some() };
        let glide = l.glide;
        let now = w.now.map(|i| &cur.specs[i as usize]);
        let before = self.prev.and_then(|p| w.before.map(|i| &p.specs[i as usize]));
        // The place first (no trig): an unposed figure needs nothing more.
        let (spec, pos, alpha) = match (now, st.gone) {
            (Some(b), None) => {
                let pos = match before {
                    Some(a) => pos_between(a, b, u, width, depth),
                    None => b.pos,
                };
                let alpha = l.born.map_or(1.0, |born| blend_weight(now_s - born, cfg.fade_s));
                (b, pos, alpha)
            }
            _ => {
                let mut g = st.gone.unwrap_or(now_s);
                if std::mem::take(&mut st.awaiting) && now_s - g >= cfg.fade_s {
                    // A stalled presenter still owes a fade to a figure it showed alive.
                    g = now_s;
                    st.gone = Some(g);
                }
                let alpha = 1.0 - blend_weight(now_s - g, cfg.fade_s);
                if alpha <= 0.0 {
                    return st;
                }
                (&l.last, l.last.pos, alpha)
            }
        };
        // Stepped: the glide's place, on the voxel grid; it hops a voxel each time the
        // glide crosses into the next.
        // A swap that jumped the anchor: from where it was drawn, over the swap's fade.
        let pos = match glide {
            Some((from, at)) if alpha > 0.0 && now_s - at < cfg.swap_s => {
                let w = f64::from(blend_weight(now_s - at, cfg.swap_s));
                [
                    from[0] + w * ring_delta(from[0], pos[0], width),
                    from[1] + w * (pos[1] - from[1]),
                    from[2] + w * ring_delta(from[2], pos[2], depth),
                ]
            }
            _ => pos,
        };
        let pos = if stepped { on_grid(pos, spec.orient) } else { pos };
        // PIC-COST: a figure the picture cannot show is not posed. Its sphere: its model's
        // (and a swap's old one's) round its anchor, at its frame's scale.
        let swap = l.swap.as_ref().filter(|(_, _, at)| now_s - at < cfg.swap_s);
        st.swap = swap.is_some();
        let seen = self.keep.is_none_or(|k| {
            k.always.contains(&key.0) || {
                let reach = |m: ModelId| {
                    let i = models.info(m);
                    f64::from(i.centre.iter().map(|v| v * v).sum::<f32>().sqrt() + i.radius)
                };
                let scale = match spec.orient {
                    Orient::Ground(_) => 1.0,
                    Orient::Axes(a) => frame_scale(a).max(1.0),
                };
                let r = reach(spec.model).max(swap.map_or(0.0, |s| reach(s.0))) * scale;
                // POSE-FAR: the body's own sphere, for its size in the picture.
                let body = |m: ModelId| f64::from(models.info(m).radius);
                let body = body(spec.model).max(swap.map_or(0.0, |s| body(s.0))) * scale;
                k.keeps(pos, r, body, width, depth)
            }
        });
        // Turn steps keep a state from frame to frame (the step shown, the blend under
        // way): kept up for an unposed figure too, so it comes back as it would have been.
        let step_turns = stepped || cfg.turn == Turn::Steps;
        if !seen && !step_turns {
            st.drawn |= alpha > 0.0;
            out.unposed.push((key.0, pos.map(|v| v as f32)));
            return st;
        }
        let axes = match (now, st.gone, before) {
            (Some(b), None, Some(a)) => between_in(a, b, u, width, depth).1,
            (Some(b), None, None) => b.orient.axes(),
            _ => l.last.orient.axes(),
        };
        // Turn steps: the step the heading is nearest, blended from the last one. (The
        // heading, an atan2, only for them.)
        let mut step_pair: Option<([[f64; 3]; 3], [[f64; 3]; 3], f32)> = None;
        let mut axes = axes;
        let blend_s = if stepped { cfg.stepped_turn_blend_s } else { cfg.turn_blend_s };
        if step_turns
            && let Orient::Ground(_) = spec.orient
        {
            let h = axes[0][0].atan2(axes[0][2]);
            let k = heading_step(h, cfg.turn_steps);
            let (shown, from, at) = match st.step {
                None => (k, k, now_s - blend_s),
                Some((shown, from, at)) if shown != k => {
                    // Mid-blend, it leaves whichever of the two shows more.
                    let w = blend_weight(now_s - at, blend_s);
                    let left = if w >= 0.5 { shown } else { from };
                    (k, left, now_s)
                }
                Some(s) => s,
            };
            st.step = Some((shown, from, at));
            let on = Orient::Ground(step_heading(shown, cfg.turn_steps)).axes();
            axes = on;
            let w = blend_weight(now_s - at, blend_s);
            if from != shown && w < 1.0 {
                step_pair = Some((Orient::Ground(step_heading(from, cfg.turn_steps)).axes(), on, w));
            }
        }
        if !seen {
            st.drawn |= alpha > 0.0;
            out.unposed.push((key.0, pos.map(|v| v as f32)));
            return st;
        }
        // The pose: the older tick's entries run on to the drawn time (they end where
        // the newer ones start), else the newer's from its own tick.
        let rig_on = cfg.rig != RigDraw::Off;
        let pose = match (before.and_then(|a| a.pose), spec.pose) {
            (Some(p), _) => p.at(td - p.tick as f64, rig_on),
            (None, Some(p)) => p.at((td - p.tick as f64).max(0.0), rig_on),
            (None, None) => [0.0; 4],
        };
        // The rig's clips (FEED-RIG, FEED-ROLLOUT): each one's weight at the drawn time,
        // as the pose's (the older tick's entry run on, else the newer's from its own
        // tick), and a loop's place on the frame clock at the animal's own phase.
        let WalkOut { figures, palette, bones, picks, pose_bones, clip_ats, .. } = out;
        clip_ats.clear();
        if rig_on {
            let older = before.map(|a| a.clips.as_slice()).unwrap_or_default();
            let newer = spec.clips.iter().filter(|c| !older.iter().any(|o| o.clip == c.clip && o.action == c.action));
            let ats = older
                .iter()
                .map(|c| (c, c.at(td - c.tick as f64)))
                .chain(newer.map(|c| (c, c.at((td - c.tick as f64).max(0.0)))));
            let hz = f64::from(cubarium_voxel::TICK_HZ);
            for (c, w) in ats {
                // an idle action only between its start and its end (rest outside)
                let time_s = match c.action {
                    Some((start, ticks)) if td < start as f64 || td > (start + ticks) as f64 => continue,
                    Some((start, _)) => (td - start as f64) / hz,
                    None => td / hz + c.phase_s,
                };
                if w > 0.0 {
                    clip_ats.push(rig::ClipAt { clip: usize::from(c.clip), time_s, weight: w });
                }
            }
            // layered in the rig's clip order, whichever tick each came from
            clip_ats.sort_by_key(|c| c.clip);
        }
        // The aim at the drawn time: the newest tick's track (it starts where the older
        // one was at its tick, so it runs on from it).
        let aim = spec.aim.map(|a| a.at(td, f64::from(cubarium_voxel::TICK_HZ)));
        let f32s = |a: [[f64; 3]; 3]| a.map(|c| c.map(|v| v as f32));
        let clip_ats = &*clip_ats;
        let mut tile_of = |model: ModelId, colours: &[PaletteEntry], axes: [[f64; 3]; 3]| {
            let info = models.info(model);
            let drawing = match (&info.rig, info.without_tracks) {
                (Some((rig, bin)), Some(rest))
                    if !rig.tracks_playing(*bin, clip_ats, aim)
                        && !clip_ats.iter().any(|at| info.action_tracks.get(at.clip).copied().unwrap_or(false)) =>
                {
                    models.info(rest)
                }
                _ => info,
            };
            let at = palette.len() as u32;
            palette.extend_from_slice(colours);
            let rigged = match &info.rig {
                Some((rig, bin)) if !clip_ats.is_empty() => {
                    rig.pose_aimed(*bin, clip_ats, aim, pose_bones);
                    let first = bones.len() as u32;
                    bones.extend_from_slice(pose_bones);
                    Some((first, pose_bones.len() as u32))
                }
                _ => None,
            };
            FigureTile {
                first: drawing.first,
                count: drawing.count,
                pos: pos.map(|v| v as f32),
                axes: f32s(axes),
                centre: drawing.centre,
                radius: drawing.radius,
                pose,
                palette: at,
                bones: rigged,
            }
        };
        let (a, b, weight_b) = match (swap, step_pair) {
            (Some((old, old_pal, at)), _) => {
                let ta = tile_of(*old, old_pal, axes);
                let tb = tile_of(spec.model, &spec.palette, axes);
                (ta, Some(tb), blend_weight(now_s - at, cfg.swap_s))
            }
            (None, Some((from, on, w))) => {
                let ta = tile_of(spec.model, &spec.palette, from);
                let tb = tile_of(spec.model, &spec.palette, on);
                (ta, Some(tb), w)
            }
            (None, None) => (tile_of(spec.model, &spec.palette, axes), None, 0.0),
        };
        let shown = b.unwrap_or(a);
        picks.push(PickFigure {
            id: key.0,
            first: shown.first,
            count: shown.count,
            pos: shown.pos,
            axes: shown.axes,
            centre: shown.centre,
            radius: shown.radius,
        });
        figures.push(FigureInstance {
            id: key.0,
            a,
            b,
            weight_b,
            alpha,
            highlight: self.highlight.filter(|h| h.0 == key.0).map_or(0.0, |h| h.1),
        });
        st.drawn |= alpha > 0.0;
        st
    }
}

// --- picking ------------------------------------------------------------------------------

/// A frame's figures for picking: the ray through a raster pixel against their cells.
#[derive(Clone, Debug, Default)]
pub struct FigurePick {
    pub s: u32,
    pub rise: u32,
    pub base: i32,
    pub width: u32,
    pub figures: Vec<PickFigure>,
    pub voxels: Arc<Vec<FigureVoxel>>,
}

impl FigurePick {
    /// Where the ray through world raster pixel `(px, py)` (`px` round the ring) first meets
    /// a cell of a figure: `(z, id)`, z in voxels along the ray.
    pub fn hit(&self, px: i32, py: i32) -> Option<(f32, u64)> {
        if self.s == 0 {
            return None;
        }
        let (s, r) = (self.s as f32, self.rise as f32 / self.s as f32);
        let rw = (self.width * self.s) as i32;
        let x = (px.rem_euclid(rw.max(1)) as f32 + 0.5) / s;
        let y0 = (self.base as f32 - py as f32 - 0.5) / s;
        // The ray: (x, y0 − r·t, t) for t (= z) from 0 on.
        let dir = [0.0, -r, 1.0];
        let mut best: Option<(f32, u64)> = None;
        for f in self.animals() {
            let w = self.width as f32;
            let dx = {
                let d = x - f.pos[0];
                d - w * (d / w).round()
            };
            let o = [dx, y0 - f.pos[1], -f.pos[2]];
            let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            // Into the model's frame: the axes are orthonormal.
            let lo = [dot(o, f.axes[0]), dot(o, f.axes[1]), dot(o, f.axes[2])];
            let ld = [dot(dir, f.axes[0]), dot(dir, f.axes[1]), dot(dir, f.axes[2])];
            let cells = self.voxels.get(f.first as usize..(f.first + f.count) as usize).unwrap_or(&[]);
            for v in cells {
                let c = v.offset().map(f32::from);
                let bmin = [c[0] - 0.5, c[1], c[2] - 0.5];
                let bmax = [c[0] + 0.5, c[1] + 1.0, c[2] + 0.5];
                let (mut t0, mut t1) = (0.0f32, f32::MAX);
                let mut hit = true;
                for i in 0..3 {
                    if ld[i].abs() < 1e-9 {
                        if lo[i] < bmin[i] || lo[i] > bmax[i] {
                            hit = false;
                            break;
                        }
                    } else {
                        let (a, b) = ((bmin[i] - lo[i]) / ld[i], (bmax[i] - lo[i]) / ld[i]);
                        t0 = t0.max(a.min(b));
                        t1 = t1.min(a.max(b));
                    }
                }
                if hit && t0 <= t1 && best.is_none_or(|(bt, _)| t0 < bt) {
                    best = Some((t0, f.id));
                }
            }
        }
        best
    }

    /// The figure with a cell nearest `(px, py)` within `radius` raster pixels.
    pub fn nearest(&self, px: i32, py: i32, radius: f32) -> Option<u64> {
        let rw = (self.width * self.s) as f32;
        let mut best: Option<(f32, u64)> = None;
        for f in self.animals() {
            for (x, y) in self.cell_points(f) {
                let d = (px as f32 + 0.5 - x).rem_euclid(rw);
                let dx = d.min(rw - d);
                let dy = py as f32 + 0.5 - y;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist <= radius && best.is_none_or(|(b, _)| dist < b) {
                    best = Some((dist, f.id));
                }
            }
        }
        best.map(|(_, id)| id)
    }

    /// FIGURE-PICK: the free camera's small-target pick, for a cursor that is near a figure
    /// but not on a pixel the figure pass names (a figure only a few pixels big, or the
    /// cursor just off its edge): the figure with a cell whose centre `project` puts nearest
    /// picture point `q`, within `reach(depth)` pixels of it, among the cells where
    /// `in_front(depth)` holds (not behind the surface under the cursor); its anchor half a
    /// voxel up (where the free camera shows the animal is, inside its body's footprint)
    /// counts as one of its cells. `project` maps a
    /// world point (voxels) to its picture point and view depth (`None`: behind the
    /// camera); each figure is taken on the lap of the ring nearest `focus_x`, and only when
    /// `may_reach` holds for its sphere (world centre, radius in voxels: a cheap cull that
    /// must hold for every figure a cell of which could pass). Ties go to
    /// the cell nearer the camera. Cells as the frame's tile places them (its anchor and
    /// axes); the pose's settle and the rig's bones are left out, a fraction of a voxel.
    pub fn near_on_screen(
        &self,
        focus_x: f32,
        q: (f32, f32),
        project: impl Fn([f32; 3]) -> Option<([f32; 2], f32)>,
        reach: impl Fn(f32) -> f32,
        in_front: impl Fn(f32) -> bool,
        may_reach: impl Fn([f32; 3], f32) -> bool,
    ) -> Option<u64> {
        self.near_on_screen_in([focus_x, 0.0, 0.0], 0, q, project, reach, in_front, may_reach)
    }

    /// [`Self::near_on_screen`] on a world that may wrap in z too (WRAP-APP): each figure taken
    /// at its lap nearest `focus`, in x always and in z when `depth` is a torus's (0: a ring's
    /// z, taken as it is).
    #[allow(clippy::too_many_arguments)]
    pub fn near_on_screen_in(
        &self,
        focus: [f32; 3],
        depth: u32,
        q: (f32, f32),
        project: impl Fn([f32; 3]) -> Option<([f32; 2], f32)>,
        reach: impl Fn(f32) -> f32,
        in_front: impl Fn(f32) -> bool,
        may_reach: impl Fn([f32; 3], f32) -> bool,
    ) -> Option<u64> {
        let w = self.width.max(1) as f32;
        let focus_x = focus[0];
        let mut best: Option<(f32, f32, u64)> = None;
        for f in self.animals() {
            let dx = f.pos[0] - focus_x;
            let z = if depth > 0 {
                let (d, dz) = (depth as f32, f.pos[2] - focus[2]);
                focus[2] + dz - d * (dz / d).round()
            } else {
                f.pos[2]
            };
            let pos = [focus_x + dx - w * (dx / w).round(), f.pos[1], z];
            let c = f.centre;
            let centre = [0, 1, 2].map(|i| pos[i] + f.axes[0][i] * c[0] + f.axes[1][i] * c[1] + f.axes[2][i] * c[2]);
            let anchor = [pos[0], pos[1] + 0.5, pos[2]];
            let to_anchor = (0..3).map(|i| (anchor[i] - centre[i]).powi(2)).sum::<f32>().sqrt();
            if !may_reach(centre, f.radius.max(to_anchor)) {
                continue;
            }
            for p in self.cell_centres(f, pos).chain([anchor]) {
                let Some((s, depth)) = project(p) else { continue };
                let d = ((s[0] - q.0).powi(2) + (s[1] - q.1).powi(2)).sqrt();
                if d <= reach(depth) && in_front(depth) && best.is_none_or(|(bd, bz, _)| d < bd || (d == bd && depth < bz)) {
                    best = Some((d, depth, f.id));
                }
            }
        }
        best.map(|(_, _, id)| id)
    }

    /// The living animals' figures, the ones a pick may name (no dead body, [`is_remains`]).
    /// `figures` keeps them all: a figure pass texel's index is into the whole frame.
    fn animals(&self) -> impl Iterator<Item = &PickFigure> {
        self.figures.iter().filter(|f| !is_remains(f.id))
    }

    /// Each cell's centre of figure `f` in the world, voxels, its anchor at `pos`.
    fn cell_centres<'a>(&'a self, f: &'a PickFigure, pos: [f32; 3]) -> impl Iterator<Item = [f32; 3]> + 'a {
        let cells = self.voxels.get(f.first as usize..(f.first + f.count) as usize).unwrap_or(&[]);
        cells.iter().map(move |v| {
            let c = v.offset().map(f32::from);
            let l = [c[0], c[1] + 0.5, c[2]];
            [0, 1, 2].map(|i| pos[i] + f.axes[0][i] * l[0] + f.axes[1][i] * l[1] + f.axes[2][i] * l[2])
        })
    }

    /// Each cell's centre of figure `f` in world raster pixels.
    fn cell_points<'a>(&'a self, f: &'a PickFigure) -> impl Iterator<Item = (f32, f32)> + 'a {
        self.cell_centres(f, f.pos).map(move |w| {
            let p = cubarium_gpu::figures::project(self.s, self.rise, self.base, w);
            (p[0], p[1])
        })
    }

    /// Where figure `id` is drawn, world raster pixels (`x` in `0..raster_w`): the middle of
    /// its cells.
    pub fn animal_at(&self, id: u64) -> Option<(f32, f32)> {
        let f = self.animals().find(|f| f.id == id)?;
        let rw = (self.width * self.s) as f32;
        let ref_x = cubarium_gpu::figures::project(self.s, self.rise, self.base, f.pos)[0];
        let (mut sx, mut sy, mut n) = (0.0f32, 0.0f32, 0.0f32);
        for (x, y) in self.cell_points(f) {
            let d = (x - ref_x + rw / 2.0).rem_euclid(rw) - rw / 2.0;
            sx += ref_x + d;
            sy += y;
            n += 1.0;
        }
        (n > 0.0).then(|| ((sx / n).rem_euclid(rw), sy / n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RIG-STATES: with the rig drawn, each state its rig plays as a clip stands its
    /// class-path move down (the sleep's and the hunker's settle, the idle head move) and
    /// keeps the breaths; a state it has no clip for, or the rig not drawn, poses as ever.
    #[test]
    fn a_state_the_rig_plays_stands_its_class_path_move_down_and_keeps_the_breaths() {
        let e = PoseEntry {
            sleep: 1.0,
            drop: 1.0,
            sleep_phase: 0.25,
            idle: 1.0,
            idle_phase: 0.5,
            head: HeadMove { start: -2.0, ticks: 10.0, dip: 0.4 },
            hunker: 0.5,
            ..PoseEntry::ZERO
        };
        let spec = |rig| PoseSpec {
            tick: 7,
            body: PoseEntry { head: HeadMove::NONE, ..e },
            head: Some(e),
            sleep: sleep::breath(7, DT),
            idle: idle::breath(7, DT),
            rig,
        };
        let class = spec(RigStates::default()).at(3.0, true);
        assert!(class[0] > 0.0 && class[2] > class[0], "the class path settles, the head dips more");
        let all = RigStates { asleep: true, idle: true, hunker: true };
        let drawn = spec(all).at(3.0, true);
        assert_eq!([drawn[0], drawn[2]], [0.0, 0.0], "no settle, no head move");
        assert_eq!([drawn[1], drawn[3]], [class[1], class[3]], "the breaths stay");
        assert_eq!(spec(all).at(3.0, false), class, "the rig not drawn: the class path");
        // the hunker played alone: the sleep still settles the body, the head still dips
        let hunker = spec(RigStates { hunker: true, ..RigStates::default() }).at(3.0, true);
        assert_eq!(hunker, class);
        let idle = spec(RigStates { idle: true, ..RigStates::default() }).at(3.0, true);
        assert_eq!(idle[0], class[0]);
        assert_eq!(idle[2], idle[0], "its head settles with the body, no move of its own");
    }

    fn spec(id: u64, model: ModelId, pos: [f64; 3], h: f64) -> Spec {
        Spec { key: (id, 0), model, pos, orient: Orient::Ground(h), palette: vec![PaletteEntry::default()], pose: None, clips: Vec::new(), aim: None }
    }

    fn one_cell(models: &mut FigureModels, key: u64) -> ModelId {
        models
            .intern(key, || {
                (vec![Cell { offset: [0, 0, 0], paint: Paint::Flat, class: CLASS_NONE, head: false, glyph: 0, bone: 0 }], 0)
            })
            .unwrap()
    }

    #[test]
    fn a_figure_moves_between_two_ticks_on_the_frame_clock() {
        let a = spec(1, ModelId(0), [10.0, 4.0, 5.0], 0.0);
        let b = spec(1, ModelId(0), [11.0, 4.0, 7.0], std::f64::consts::FRAC_PI_2);
        let (p, axes) = between(&a, &b, 0.25, 64.0);
        assert_eq!(p, [10.25, 4.0, 5.5]);
        // A quarter of the way through a quarter turn: forward at π/8 from +z.
        let h = axes[0][0].atan2(axes[0][2]);
        assert!((h - std::f64::consts::FRAC_PI_8).abs() < 1e-9, "{h}");
        // Round the ring the short way: from x 63.5 to 0.5 crosses the seam.
        let c = spec(1, ModelId(0), [63.5, 4.0, 5.0], 0.0);
        let d = spec(1, ModelId(0), [0.5, 4.0, 5.0], 0.0);
        assert_eq!(between(&c, &d, 0.5, 64.0).0[0], 64.0);
        // A jump is drawn where it lands.
        let far = spec(1, ModelId(0), [30.0, 4.0, 5.0], 0.0);
        assert_eq!(between(&a, &far, 0.5, 64.0).0, far.pos);
    }

    /// PIC-COST: the walk kept between ticks follows each tick's roster: figures come out in
    /// id order whatever order a tick lists them in, one that left still fades from where it
    /// was, one that came is drawn at its own place, and each moves between its own two ticks
    /// though the roster's order changed.
    #[test]
    fn a_frame_draws_every_live_figure_in_id_order_as_the_roster_changes() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let cfg = FigureConfig { fade_s: 10.0, ..FigureConfig::default() };
        let mut track = FigureTrack::new(cfg, 64);
        track.push(100, &[spec(9, m, [9.0, 1.0, 1.0], 0.0), spec(3, m, [3.0, 1.0, 1.0], 0.0)], 5.0);
        track.push(101, &[spec(5, m, [5.0, 1.0, 1.0], 0.0), spec(9, m, [13.0, 1.0, 1.0], 0.0)], 5.05);
        let (frame, picks) = track.frame(101.5, None, &models);
        let ids: Vec<u64> = frame.figures.iter().map(|f| f.id).collect();
        assert_eq!(ids, [3, 5, 9], "every live figure, in id order");
        assert_eq!(picks.iter().map(|p| p.id).collect::<Vec<_>>(), ids);
        let x = |id: u64| frame.figures.iter().find(|f| f.id == id).unwrap().a.pos[0];
        assert_eq!(x(3), 3.0, "gone: drawn where it was last");
        assert!(frame.figures[0].alpha < 1.0, "and fading");
        assert_eq!(x(5), 5.0, "new: at its own place");
        assert_eq!(x(9), 11.0, "half way between its two ticks");
        // A third tick drops 3 from the walk once its fade is over and puts 1 first.
        track.push(102, &[spec(1, m, [1.0, 1.0, 1.0], 0.0), spec(9, m, [15.0, 1.0, 1.0], 0.0), spec(5, m, [5.0, 1.0, 1.0], 0.0)], 20.0);
        let ids: Vec<u64> = track.frame(102.5, None, &models).0.figures.iter().map(|f| f.id).collect();
        assert_eq!(ids, [1, 5, 9]);
    }

    /// PIC-COST: a keep with one copy's ground (x and z 10..20), a world 256 round, the light
    /// straight down unless given, `margin` voxels round each body.
    fn keep(toward: [f64; 3], margin: f64, always: Vec<u64>) -> FigureKeep {
        FigureKeep { grounds: vec![([10.0, 20.0], [10.0, 20.0])], height: 32.0, toward, margin, always, sight: None }
    }

    fn posed_ids(frame: &FigureFrame) -> Vec<u64> {
        frame.figures.iter().map(|f| f.id).collect()
    }

    /// PIC-COST: given what the picture can show, a frame poses a body in view and one just
    /// outside it within the margin, not one far outside, and a followed or highlighted one
    /// wherever it is; the one left out keeps its place.
    #[test]
    fn a_frame_poses_what_the_view_and_its_margin_hold_and_the_followed_anywhere() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let mut track = FigureTrack::new(FigureConfig::default(), 256);
        let specs = [
            spec(1, m, [15.0, 1.0, 15.0], 0.0),
            // 2 voxels past the ground's edge: inside the 4-voxel margin.
            spec(2, m, [22.0, 1.0, 15.0], 0.0),
            // 40 past it: out.
            spec(3, m, [60.0, 1.0, 15.0], 0.0),
            // as far, but followed.
            spec(4, m, [60.0, 1.0, 15.0], 0.0),
        ];
        track.push(100, &specs, 5.0);
        track.keep(Some(keep([0.0, 1.0, 0.0], 4.0, vec![4])));
        let (frame, picks) = track.frame(100.0, None, &models);
        assert_eq!(posed_ids(&frame), [1, 2, 4]);
        assert_eq!(picks.iter().map(|p| p.id).collect::<Vec<_>>(), [1, 2, 4], "picks are the posed figures");
        assert_eq!(track.unposed(), [(3, [60.0, 1.0, 15.0])]);
        // A frame given nothing poses every figure.
        let (frame, _) = track.frame(100.5, None, &models);
        assert_eq!(posed_ids(&frame), [1, 2, 3, 4]);
        assert!(track.unposed().is_empty());
    }

    /// PIC-COST: a body out of view whose shadow falls into it is posed. With the light from
    /// +x at 45 degrees, a body at x 33, 12 up, shades x 21 at the ground and x 20 a voxel up
    /// (in view); one at x 120 shades nothing in view; under a light set on the horizon (DUSK-
    /// SHADOWS: any light above it casts, however low), the first is left out too.
    #[test]
    fn a_caster_out_of_view_whose_shadow_falls_in_it_is_posed() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let specs = [spec(1, m, [33.0, 12.0, 15.0], 0.0), spec(2, m, [120.0, 12.0, 15.0], 0.0)];
        let mut track = FigureTrack::new(FigureConfig::default(), 256);
        track.push(100, &specs, 5.0);
        track.keep(Some(keep([s, s, 0.0], 4.0, Vec::new())));
        assert_eq!(posed_ids(&track.frame(100.0, None, &models).0), [1]);
        let set = [1.0, 0.0, 0.0];
        track.keep(Some(keep(set, 4.0, Vec::new())));
        assert_eq!(posed_ids(&track.frame(100.2, None, &models).0), Vec::<u64>::new());
    }

    /// PIC-COST: the test holds round the seams: x on a ring, and z only on a torus.
    #[test]
    fn the_keep_finds_a_body_across_the_worlds_seams() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        // The ground across the ring's seam: x -6..4 of a world 64 round.
        let seam = FigureKeep { grounds: vec![([-6.0, 4.0], [10.0, 20.0])], height: 32.0, toward: [0.0, 1.0, 0.0], margin: 1.0, always: Vec::new(), sight: None };
        let mut ring = FigureTrack::new(FigureConfig::default(), 64);
        ring.push(100, &[spec(1, m, [62.0, 1.0, 15.0], 0.0), spec(2, m, [30.0, 1.0, 15.0], 0.0)], 5.0);
        ring.keep(Some(seam));
        assert_eq!(posed_ids(&ring.frame(100.0, None, &models).0), [1], "x 62 is x -2 a lap round");
        // z 60..70 of a torus 64 deep holds z 3 (67 a lap round); a ring's z does not wrap.
        let deep = FigureKeep { grounds: vec![([10.0, 20.0], [60.0, 70.0])], height: 32.0, toward: [0.0, 1.0, 0.0], margin: 1.0, always: Vec::new(), sight: None };
        let body = [spec(1, m, [15.0, 1.0, 3.0], 0.0)];
        let mut torus = FigureTrack::new(FigureConfig::default(), 64).wrapping_z(Some(64));
        torus.push(100, &body, 5.0);
        torus.keep(Some(deep.clone()));
        assert_eq!(posed_ids(&torus.frame(100.0, None, &models).0), [1]);
        let mut ring = FigureTrack::new(FigureConfig::default(), 64);
        ring.push(100, &body, 5.0);
        ring.keep(Some(deep));
        assert_eq!(posed_ids(&ring.frame(100.0, None, &models).0), Vec::<u64>::new());
    }

    /// POSE-FAR: a sight looking along `forward` from `eye`, `focal_px` pixels a voxel at unit
    /// depth, leaving out bodies under `min_px` across and shadows under `shadow_min_px`.
    fn sight(eye: [f64; 3], forward: [f64; 3], focal_px: f64, min_px: f64, shadow_min_px: f64) -> Option<FigureSight> {
        Some(FigureSight { eye, forward, focal_px, flat_px: 0.0, min_px, shadow_min_px, ..FigureSight::default() })
    }

    /// POSE-FAR: a body 1 voxel round (reach 1) at view depth 100 has its nearest point 99
    /// voxels in front: it spans 2 f / 99 pixels. At f = 74.25 that is exactly 1.5: just over
    /// it is posed, just under it is not (its shadow's least set out of reach).
    #[test]
    fn a_body_just_over_the_least_size_is_kept_and_just_under_it_is_not() {
        let at = |f: f64| FigureKeep {
            sight: sight([15.0, 1.0, -85.0], [0.0, 0.0, 1.0], f, 1.5, 1.0e9),
            ..keep([0.0, 1.0, 0.0], 4.0, Vec::new())
        };
        let f = 1.5 * 99.0 / 2.0;
        let px = at(f).view_px([15.0, 1.0, 15.0], 1.0, 1.0, 256.0, 0.0).unwrap();
        assert!((px - 1.5).abs() < 1e-9, "{px}");
        assert!(at(f * 1.01).keeps([15.0, 1.0, 15.0], 1.0, 1.0, 256.0, 0.0));
        assert!(!at(f * 0.99).keeps([15.0, 1.0, 15.0], 1.0, 1.0, 256.0, 0.0));
        // A least size of 0 keeps any body in view; a parallel view sizes it the same anywhere.
        let none = FigureKeep { sight: sight([15.0, 1.0, -85.0], [0.0, 0.0, 1.0], f * 0.01, 0.0, 0.0), ..at(f) };
        assert!(none.keeps([15.0, 1.0, 15.0], 1.0, 1.0, 256.0, 0.0));
        let flat = |px_a_voxel: f64| FigureKeep {
            sight: Some(FigureSight { flat_px: px_a_voxel, ..at(f).sight.unwrap() }),
            ..at(f)
        };
        assert!(flat(0.76).keeps([15.0, 1.0, 15.0], 1.0, 1.0, 256.0, 0.0), "2 x 0.76 = 1.52 px");
        assert!(!flat(0.74).keeps([15.0, 1.0, 15.0], 1.0, 1.0, 256.0, 0.0), "2 x 0.74 = 1.48 px");
    }

    /// POSE-FAR: a body behind the eye's plane (or at it) is never left out for its size.
    #[test]
    fn a_body_at_the_eye_is_kept_whatever_its_size() {
        let k = FigureKeep { sight: sight([15.0, 1.0, 15.0], [0.0, 0.0, 1.0], 1.0e-6, 1.5, 1.5), ..keep([0.0, 1.0, 0.0], 4.0, Vec::new()) };
        assert!(k.keeps([15.0, 1.0, 15.5], 1.0, 1.0, 256.0, 0.0));
    }

    /// POSE-FAR: the size is the nearest drawn copy's, across the ring's seam (x) and the
    /// torus's (z). The eye looks along +x from x -102: the copy of x 62 at x -2 (a world 64
    /// round) is 100 deep, the body's own place 164. At f = 79.2 the copy spans 1.6 px (kept at
    /// 1.5) and x 62 itself 0.97 (not).
    #[test]
    fn the_size_is_the_nearest_copys_across_the_seams() {
        let ring = FigureKeep {
            grounds: vec![([-6.0, 4.0], [10.0, 20.0]), ([58.0, 68.0], [10.0, 20.0])],
            sight: sight([-102.0, 1.0, 15.0], [1.0, 0.0, 0.0], 79.2, 1.5, 1.0e9),
            ..keep([0.0, 1.0, 0.0], 1.0, Vec::new())
        };
        let px = ring.view_px([62.0, 1.0, 15.0], 1.0, 1.0, 64.0, 0.0).unwrap();
        assert!((px - 2.0 * 79.2 / 99.0).abs() < 1e-9, "the copy at x -2: {px}");
        assert!(ring.keeps([62.0, 1.0, 15.0], 1.0, 1.0, 64.0, 0.0));
        let far_only = FigureKeep { grounds: vec![([58.0, 68.0], [10.0, 20.0])], ..ring.clone() };
        assert!(!far_only.keeps([62.0, 1.0, 15.0], 1.0, 1.0, 64.0, 0.0), "only x 62 drawn: 0.97 px");
        // The same along z on a torus 64 deep: the copy of z 62 at z -2.
        let torus = FigureKeep {
            grounds: vec![([10.0, 20.0], [-6.0, 4.0])],
            sight: sight([15.0, 1.0, -102.0], [0.0, 0.0, 1.0], 79.2, 1.5, 1.0e9),
            ..ring
        };
        assert!(torus.keeps([15.0, 1.0, 62.0], 1.0, 1.0, 64.0, 64.0));
        assert!(!torus.keeps([15.0, 1.0, 62.0], 1.0, 1.0, 64.0, 0.0), "a ring's z does not wrap");
    }

    /// POSE-FAR: a caster out of view is kept for its shadow only while the shadow is big
    /// enough. The light from +x at 45 degrees (stretch 2), the eye looking straight down from
    /// y 100: the caster at y 12 (reach 1) is 87 deep, its footprint 99: the shadow spans at
    /// most 2 x 2 f / 87 px, 1.5 at f = 32.625.
    #[test]
    fn a_shadow_under_its_least_size_does_not_keep_its_caster() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let at = |f: f64| FigureKeep {
            sight: sight([15.0, 100.0, 15.0], [0.0, -1.0, 0.0], f, 1.0e9, 1.5),
            ..keep([s, s, 0.0], 4.0, Vec::new())
        };
        let f = 1.5 * 87.0 / 4.0;
        let c = [33.0, 12.0, 15.0];
        assert_eq!(at(f).view_px(c, 1.0, 1.0, 256.0, 0.0), None, "out of view");
        assert!(at(f * 1.01).keeps(c, 1.0, 1.0, 256.0, 0.0));
        assert!(!at(f * 0.99).keeps(c, 1.0, 1.0, 256.0, 0.0));
    }

    /// POSE-FAR: inside a copy's ground but wholly outside a side plane of the view (beyond its
    /// own reach and the margin) a body is not in view; within them it is. One plane, x >= 12
    /// (`[1, 0, 0, -12]`), margin 4, reach 1 (5 in all): x 6.5 is 5.5 out (not kept), x 7.5 is
    /// 4.5 out (kept); the light straight down, its shadow is as far out.
    #[test]
    fn a_body_outside_a_side_plane_by_more_than_its_reach_and_margin_is_not_in_view() {
        let k = FigureKeep {
            sight: Some(FigureSight { planes: vec![[1.0, 0.0, 0.0, -12.0]], focal_px: 1.0e6, ..FigureSight::default() }),
            ..keep([0.0, 1.0, 0.0], 4.0, Vec::new())
        };
        let r = 1.0;
        assert!(!k.keeps([6.5, 1.0, 15.0], r, r, 256.0, 0.0), "5.5 outside");
        assert!(k.keeps([7.5, 1.0, 15.0], r, r, 256.0, 0.0), "4.5 outside");
        assert!(k.keeps([15.0, 1.0, 15.0], r, r, 256.0, 0.0), "inside");
        // The same body a lap round (x 6.5 + 256) is the same body: not kept either.
        assert!(!k.keeps([262.5, 1.0, 15.0], r, r, 256.0, 0.0));
    }

    /// POSE-FAR: the plane test is of where the picture draws a body, lowered by the bend. A
    /// floor plane y >= 0 (`[0, 1, 0, 0]`), margin 4: a body at y 10 is drawn 100 lower when it
    /// is 20 voxels over the ground past a bend k 1 / 4 measured from x 15 z 15 flat for 0
    /// (k e^2 = 100): drawn at y -90, outside; with no bend it is inside.
    #[test]
    fn the_plane_test_is_of_where_the_bend_draws_a_body() {
        let sight = |k: f64| FigureSight { planes: vec![[0.0, 1.0, 0.0, 0.0]], bend: [15.0, 15.0, k, 0.0], focal_px: 1.0e6, ..FigureSight::default() };
        let wide = |k: f64| FigureKeep { grounds: vec![([0.0, 60.0], [0.0, 60.0])], sight: Some(sight(k)), ..keep([0.0, 1.0, 0.0], 4.0, Vec::new()) };
        assert_eq!(sight(0.25).drawn([35.0, 10.0, 15.0]), [35.0, -90.0, 15.0]);
        assert!(!wide(0.25).keeps([35.0, 10.0, 15.0], 1.0, 1.0, 256.0, 0.0), "bent out of view");
        assert!(wide(0.0).keeps([35.0, 10.0, 15.0], 1.0, 1.0, 256.0, 0.0), "flat: in view");
        assert!(wide(0.25).keeps([15.0, 10.0, 15.0], 1.0, 1.0, 256.0, 0.0), "at the bend's centre: not lowered");
    }

    /// POSE-FAR: nothing past the draw distance over the ground from the eye (its reach and the
    /// margin aside) is in view, and a shadow's fall is measured at its nearest point. Eye at x
    /// 0 z 15, draw distance 30, margin 4, reach 1: a body at x 34.5 is 34.5 away, 4.5 past
    /// (kept); at x 35.5, 5.5 past (not). Light from +x at 45 degrees (5 voxels round the
    /// fall): a caster at x 45 y 12 falls back to x 29 (kept); at x 50 y 2 only to x 44, 14
    /// past (not).
    #[test]
    fn nothing_past_the_draw_distance_is_in_view() {
        let k = |toward: [f64; 3]| FigureKeep {
            grounds: vec![([-100.0, 100.0], [-100.0, 100.0])],
            sight: Some(FigureSight { eye: [0.0, 50.0, 15.0], draw_distance: 30.0, focal_px: 1.0e6, ..FigureSight::default() }),
            ..keep(toward, 4.0, Vec::new())
        };
        let down = k([0.0, 1.0, 0.0]);
        assert!(down.keeps([34.5, 1.0, 15.0], 1.0, 1.0, 256.0, 0.0));
        assert!(!down.keeps([35.5, 1.0, 15.0], 1.0, 1.0, 256.0, 0.0));
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let slant = k([s, s, 0.0]);
        assert_eq!(slant.view_px([45.0, 12.0, 15.0], 1.0, 1.0, 256.0, 0.0), None);
        assert!(slant.keeps([45.0, 12.0, 15.0], 1.0, 1.0, 256.0, 0.0), "its fall reaches x 29");
        assert!(!slant.keeps([50.0, 2.0, 15.0], 1.0, 1.0, 256.0, 0.0), "its fall ends at x 44");
    }

    /// POSE-FAR: a caster outside the view's planes is kept while its shadow's fall crosses
    /// into the view, and not once the whole fall lies outside one plane. One plane x <= 10
    /// (`[-1, 0, 0, 10]`), light from +x at 45 degrees (the fall runs toward -x as it drops,
    /// to y -4: the margin below the ground), margin 4, reach 1 (a sphere's shadow is a
    /// cylinder of its radius: 5 voxels round the fall): a caster at x 30 y 14 falls to x 12,
    /// 2 outside: kept; at x 19 y 2 (inside the ground's range, 9 outside the plane) to x 13:
    /// kept; at x 30 y 2 to x 24, 14 outside: not, though its footprint (x 28) is inside the
    /// grounds' reach.
    #[test]
    fn a_caster_out_of_view_is_kept_while_its_shadows_fall_crosses_into_it() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let k = FigureKeep {
            grounds: vec![([0.0, 20.0], [10.0, 20.0])],
            sight: Some(FigureSight { planes: vec![[-1.0, 0.0, 0.0, 10.0]], focal_px: 1.0e6, ..FigureSight::default() }),
            ..keep([s, s, 0.0], 4.0, Vec::new())
        };
        assert_eq!(k.view_px([30.0, 14.0, 15.0], 1.0, 1.0, 256.0, 0.0), None, "out of view itself");
        assert!(k.keeps([30.0, 14.0, 15.0], 1.0, 1.0, 256.0, 0.0));
        assert_eq!(k.view_px([19.0, 2.0, 15.0], 1.0, 1.0, 256.0, 0.0), None, "outside the plane");
        assert!(k.keeps([19.0, 2.0, 15.0], 1.0, 1.0, 256.0, 0.0));
        assert!(!k.keeps([33.0, 12.0, 15.0], 1.0, 1.0, 256.0, 0.0), "falls to x 17, 7 outside");
        assert!(!k.keeps([30.0, 2.0, 15.0], 1.0, 1.0, 256.0, 0.0));
        let grounds_only = FigureKeep { sight: None, ..k.clone() };
        assert!(grounds_only.keeps([30.0, 2.0, 15.0], 1.0, 1.0, 256.0, 0.0), "the grounds alone keep it");
    }

    /// POSE-FAR: a followed (or highlighted) animal far too small to see is still posed in
    /// full; another as small is not, and is left with its place.
    #[test]
    fn a_followed_animal_too_small_to_see_is_still_posed() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let mut track = FigureTrack::new(FigureConfig::default(), 256);
        track.push(100, &[spec(1, m, [15.0, 1.0, 15.0], 0.0), spec(2, m, [16.0, 1.0, 15.0], 0.0)], 5.0);
        let tiny = FigureKeep { sight: sight([15.0, 1.0, -985.0], [0.0, 0.0, 1.0], 1.0, 1.5, 1.5), ..keep([0.0, 1.0, 0.0], 4.0, vec![2]) };
        track.keep(Some(tiny));
        let (frame, picks) = track.frame(100.5, None, &models);
        assert_eq!(posed_ids(&frame), [2]);
        assert_eq!(picks.len(), 1);
        assert_eq!(track.unposed(), [(1, [15.0, 1.0, 15.0])]);
    }

    /// POSE-FAR: a body that shrinks under the least size while it walks and turns, then comes
    /// back over it, is drawn on its return exactly as a track that always posed it draws it.
    #[test]
    fn a_body_that_comes_back_over_the_least_size_is_drawn_as_if_it_never_left() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let cfg = FigureConfig { turn: Turn::Steps, turn_blend_s: 0.5, ..FigureConfig::default() };
        let mut always = FigureTrack::new(cfg.clone(), 256);
        let mut shrunk = FigureTrack::new(cfg, 256);
        let hz = f64::from(cubarium_voxel::TICK_HZ);
        let ticks = [(100, 15.0, 0.0), (101, 15.5, 0.0), (102, 16.0, std::f64::consts::FRAC_PI_2), (103, 16.5, std::f64::consts::FRAC_PI_2)];
        let at = |f: f64| FigureKeep { sight: sight([15.0, 1.0, -985.0], [0.0, 0.0, 1.0], f, 1.5, 1.5), ..keep([0.0, 1.0, 0.0], 4.0, Vec::new()) };
        for (i, &(tick, x, h)) in ticks.iter().enumerate() {
            let s = [spec(1, m, [x, 1.0, 15.0], h)];
            always.push(tick, &s, tick as f64 / hz);
            shrunk.push(tick, &s, tick as f64 / hz);
            for f in [0.25, 0.5, 0.75] {
                let t = tick as f64 + f;
                let (seen, _) = always.frame(t, None, &models);
                let small = (1..3).contains(&i);
                // ~0.003 px while small (focal 1 at ~1000 deep), thousands of px otherwise.
                shrunk.keep(Some(at(if small { 1.0 } else { 1.0e6 })));
                let (drawn, _) = shrunk.frame(t, None, &models);
                if small {
                    assert!(drawn.figures.is_empty(), "too small at {t}");
                } else {
                    assert_eq!(drawn.figures, seen.figures, "at {t}");
                }
            }
        }
        let (last, _) = always.frame(103.75, None, &models);
        assert!(last.figures[0].b.is_some(), "a test of a blend under way");
    }

    /// PIC-COST: a body that leaves the view while it walks and turns (turn steps, whose blend
    /// is a state kept frame to frame) comes back drawn exactly as a track that always posed
    /// it draws it; while out, its place is the one that track draws.
    #[test]
    fn a_body_that_leaves_and_comes_back_is_drawn_as_if_it_never_left() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let cfg = FigureConfig { turn: Turn::Steps, turn_blend_s: 0.5, ..FigureConfig::default() };
        let mut always = FigureTrack::new(cfg.clone(), 256);
        let mut left = FigureTrack::new(cfg, 256);
        let hz = f64::from(cubarium_voxel::TICK_HZ);
        let ticks = [(100, 15.0, 0.0), (101, 15.5, 0.0), (102, 16.0, std::f64::consts::FRAC_PI_2), (103, 16.5, std::f64::consts::FRAC_PI_2)];
        // Out of view: a ground far from it.
        let away = FigureKeep { grounds: vec![([100.0, 110.0], [100.0, 110.0])], ..keep([0.0, 1.0, 0.0], 4.0, Vec::new()) };
        for (i, &(tick, x, h)) in ticks.iter().enumerate() {
            let s = [spec(1, m, [x, 1.0, 15.0], h)];
            always.push(tick, &s, tick as f64 / hz);
            left.push(tick, &s, tick as f64 / hz);
            for f in [0.25, 0.5, 0.75] {
                let t = tick as f64 + f;
                let (seen, _) = always.frame(t, None, &models);
                let out = (1..3).contains(&i);
                left.keep(out.then(|| away.clone()));
                let (drawn, _) = left.frame(t, None, &models);
                if out {
                    assert!(drawn.figures.is_empty(), "out of view at {t}");
                    assert_eq!(left.unposed(), [(1, seen.figures[0].a.pos)], "its place at {t}");
                } else {
                    assert_eq!(drawn.figures, seen.figures, "at {t}");
                }
            }
        }
        // The turn's blend began while it was out and is still under way when it comes back.
        let (last, _) = always.frame(103.75, None, &models);
        assert!(last.figures[0].b.is_some(), "a test of a blend under way");
    }

    /// PIC-COST: a frame at the clock of the one before (a paused world) poses every figure
    /// whatever it is given, so a camera moving over a still world changes nothing drawn.
    #[test]
    fn a_frame_at_the_last_frames_clock_poses_every_figure() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let mut track = FigureTrack::new(FigureConfig::default(), 256);
        track.push(100, &[spec(1, m, [15.0, 1.0, 15.0], 0.0), spec(2, m, [60.0, 1.0, 15.0], 0.0)], 5.0);
        let (before, _) = track.frame(100.5, None, &models);
        track.keep(Some(keep([0.0, 1.0, 0.0], 4.0, Vec::new())));
        let (still, _) = track.frame(100.5, None, &models);
        assert_eq!(still, before);
        track.keep(Some(keep([0.0, 1.0, 0.0], 4.0, Vec::new())));
        assert_eq!(posed_ids(&track.frame(100.6, None, &models).0), [1], "the clock moved: kept to the view");
    }

    #[test]
    fn the_track_draws_one_pack_interval_behind_the_clock() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let mut track = FigureTrack::new(FigureConfig::default(), 64);
        track.push(100, &[spec(7, m, [10.0, 4.0, 5.0], 0.0)], 5.0);
        track.push(101, &[spec(7, m, [12.0, 4.0, 5.0], 0.0)], 5.05);
        let x_at = |track: &mut FigureTrack, t: f64| track.frame(t, None, &models).0.figures[0].a.pos[0];
        assert_eq!(x_at(&mut track, 101.0), 10.0, "at the newest tick: the one before");
        assert_eq!(x_at(&mut track, 101.5), 11.0);
        assert_eq!(x_at(&mut track, 102.5), 12.0, "past a whole interval it holds the newest");
    }

    #[test]
    fn a_birth_fades_in_a_death_fades_out_and_the_first_tick_shows_whole() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let cfg = FigureConfig { fade_s: 1.0, ..FigureConfig::default() };
        let mut track = FigureTrack::new(cfg, 64);
        let tick_s = |t: u64| t as f64 / f64::from(cubarium_voxel::TICK_HZ);
        track.push(0, &[spec(1, m, [1.0, 1.0, 1.0], 0.0)], tick_s(0));
        let alpha = |track: &mut FigureTrack, t: f64, id: u64| {
            track.frame(t, None, &models).0.figures.iter().find(|f| f.id == id).map(|f| f.alpha)
        };
        assert_eq!(alpha(&mut track, 0.0, 1), Some(1.0), "there from the start");
        track.push(1, &[spec(1, m, [1.0, 1.0, 1.0], 0.0), spec(2, m, [5.0, 1.0, 1.0], 0.0)], tick_s(1));
        assert_eq!(alpha(&mut track, 1.0, 2), Some(0.0), "born: from nothing");
        let half = alpha(&mut track, 11.0, 2).unwrap();
        assert!((half - 0.5).abs() < 1e-6, "{half}");
        track.push(2, &[spec(2, m, [5.0, 1.0, 1.0], 0.0)], tick_s(2));
        let leaving = alpha(&mut track, 12.0, 1).unwrap();
        assert!((leaving - 0.5).abs() < 1e-6, "dead: half gone halfway: {leaving}");
        track.push(25, &[spec(2, m, [5.0, 1.0, 1.0], 0.0)], tick_s(25));
        assert_eq!(alpha(&mut track, 25.0, 1), None, "gone after the fade");
    }

    #[test]
    fn a_swap_that_jumps_the_anchor_glides_over_the_fade_and_a_step_does_not() {
        let mut models = FigureModels::default();
        let (m1, m2) = (one_cell(&mut models, 1), one_cell(&mut models, 2));
        let cfg = FigureConfig { swap_s: 1.0, ..FigureConfig::default() };
        let pos = |track: &mut FigureTrack, t: f64| track.frame(t, None, &models).1[0].pos;
        // A rider lets go: a new model three voxels down and across in one tick.
        let mut track = FigureTrack::new(cfg.clone(), 64);
        track.push(0, &[spec(1, m1, [10.0, 4.0, 5.0], 0.0)], 0.0);
        track.push(1, &[spec(1, m2, [10.0, 1.0, 8.0], 0.0)], 0.05);
        assert_eq!(pos(&mut track, 1.0), [10.0, 4.0, 5.0], "it starts where it was drawn");
        assert_eq!(pos(&mut track, 11.0), [10.0, 2.5, 6.5], "half way at half the fade");
        assert_eq!(pos(&mut track, 30.0), [10.0, 1.0, 8.0], "and lands after it");
        // A size bin changing under a walking body: no glide, it is where the tick puts it.
        let mut track = FigureTrack::new(cfg, 64);
        track.push(0, &[spec(1, m1, [10.0, 4.0, 5.0], 0.0)], 0.0);
        track.push(1, &[spec(1, m2, [10.4, 4.0, 5.0], 0.0)], 0.05);
        assert_eq!(pos(&mut track, 11.0), [10.4, 4.0, 5.0]);
    }

    #[test]
    fn a_model_swap_cross_fades_from_the_old_model_to_the_new() {
        let mut models = FigureModels::default();
        let (m1, m2) = (one_cell(&mut models, 1), one_cell(&mut models, 2));
        let cfg = FigureConfig { swap_s: 1.0, ..FigureConfig::default() };
        let mut track = FigureTrack::new(cfg, 64);
        track.push(0, &[spec(1, m1, [1.0, 1.0, 1.0], 0.0)], 0.0);
        track.push(1, &[spec(1, m2, [1.0, 1.0, 1.0], 0.0)], 0.05);
        let at = |track: &mut FigureTrack, t: f64| {
            let f = track.frame(t, None, &models).0.figures[0];
            (f.a.first, f.b.map(|b| b.first), f.weight_b)
        };
        let (a, b, w) = at(&mut track, 1.0);
        assert_eq!((a, b), (models.info(m1).first, Some(models.info(m2).first)));
        assert_eq!(w, 0.0);
        let (_, _, w) = at(&mut track, 11.0);
        assert!((w - 0.5).abs() < 1e-6, "{w}");
        let (a, b, _) = at(&mut track, 30.0);
        assert_eq!((a, b), (models.info(m2).first, None), "done: the new model alone");
    }

    #[test]
    fn turn_steps_blend_from_the_last_step_to_the_next() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let cfg = FigureConfig { turn: Turn::Steps, turn_steps: 4, turn_blend_s: 1.0, ..FigureConfig::default() };
        let mut track = FigureTrack::new(cfg, 64);
        track.push(0, &[spec(1, m, [1.0, 1.0, 1.0], 0.0)], 0.0);
        let f = track.frame(0.0, None, &models).0.figures[0];
        assert!(f.b.is_none(), "settled on its step");
        track.push(1, &[spec(1, m, [1.0, 1.0, 1.0], std::f64::consts::FRAC_PI_2)], 0.05);
        // Halfway through the tick the heading is π/4: still step 0 (a tie rounds away).
        let f = track.frame(1.4, None, &models).0.figures[0];
        assert!(f.b.is_none(), "{f:?}");
        let f = track.frame(1.8, None, &models).0.figures[0];
        let b = f.b.expect("blending into step 1");
        assert!((f.a.axes[0][2] - 1.0).abs() < 1e-6 && (b.axes[0][0] - 1.0).abs() < 1e-6);
        assert_eq!(f.weight_b, 0.0);
        let f = track.frame(1.8 + 10.0, None, &models).0.figures[0];
        assert!((f.weight_b - 0.5).abs() < 1e-6, "{f:?}");
    }

    /// Whether `x` is a whole number of voxels plus `phase`.
    fn on(x: f32, phase: f32) -> bool {
        let d = x - phase;
        (d - d.round()).abs() < 1e-4
    }

    /// The forward heading of a tile's axes, in steps of `steps` a turn.
    fn steps_of(axes: [[f32; 3]; 3], steps: u32) -> f64 {
        let h = f64::from(axes[0][0]).atan2(f64::from(axes[0][2]));
        h / std::f64::consts::TAU * f64::from(steps)
    }

    #[test]
    fn stepped_movement_draws_every_frame_on_the_voxel_grid_and_a_step_heading() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        for (movement, expect_grid) in [(Movement::Stepped, true), (Movement::Smooth, false)] {
            let cfg = FigureConfig { movement, turn_steps: 16, ..FigureConfig::default() };
            let mut track = FigureTrack::new(cfg, 64);
            // Off the grid at both ends, across voxels, turning by an odd angle; a flyer's
            // height in between rows.
            track.push(10, &[spec(1, m, [10.3, 4.2, 5.7], 0.37)], 0.5);
            track.push(11, &[spec(1, m, [13.1, 4.9, 3.4], 1.91)], 0.55);
            let (mut all_on, mut xs, mut headings_on) = (true, Vec::new(), true);
            for i in 0..=40 {
                let (frame, picks) = track.frame(11.0 + f64::from(i) / 40.0, None, &models);
                let f = frame.figures[0];
                for t in std::iter::once(f.a).chain(f.b) {
                    all_on &= on(t.pos[0], 0.5) && on(t.pos[1], 0.0) && on(t.pos[2], 0.5);
                    let k = steps_of(t.axes, 16);
                    headings_on &= (k - k.round()).abs() < 1e-4;
                }
                assert_eq!(picks[0].pos, f.b.unwrap_or(f.a).pos, "picking reads the place drawn");
                if expect_grid {
                    assert!(frame.whole_pixels, "stepped places at whole pixels whatever subpixel says");
                    assert!(f.b.is_none(), "a heading step snaps (stepped_turn_blend_s 0)");
                }
                xs.push(f.a.pos[0]);
            }
            assert_eq!(all_on, expect_grid, "{movement:?}: every frame on the grid");
            assert_eq!(headings_on, expect_grid, "{movement:?}: every heading on a step");
            if expect_grid {
                xs.dedup();
                assert_eq!(xs, vec![10.5, 11.5, 12.5, 13.5], "it hops a voxel at a time, every voxel on the way");
            }
        }
    }

    #[test]
    fn on_a_wall_the_anchor_cells_box_lands_on_whole_voxels() {
        // A climber facing up a wall whose outward normal is −x: the axes `specs` builds.
        let (ux, uz, fy) = (-1.0f64, 0.0f64, 1.0f64);
        let orient = Orient::Axes([[0.0, fy, 0.0], [ux, 0.0, uz], [fy * uz, 0.0, -fy * ux]]);
        let p = on_grid([7.81, 3.37, 2.62], orient);
        let ax = orient.axes();
        // The anchor cell's box in the world: corner + each axis × [lo, hi].
        let (lo, hi) = ([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5]);
        for i in 0..3 {
            let a: f64 = p[i] + (0..3).map(|k| ax[k][i] * lo[k]).sum::<f64>();
            let b: f64 = p[i] + (0..3).map(|k| ax[k][i] * hi[k]).sum::<f64>();
            for v in [a, b] {
                assert!((v - v.round()).abs() < 1e-9, "axis {i}: {a}..{b} from {p:?}");
            }
        }
    }

    #[test]
    fn toggling_the_motion_changes_the_next_frames_placement_and_back() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let cfg = FigureConfig { turn: Turn::Steps, turn_steps: 16, turn_blend_s: 1.0, ..FigureConfig::default() };
        let mut track = FigureTrack::new(cfg, 64);
        track.push(10, &[spec(1, m, [10.3, 4.0, 5.7], 0.0)], 0.5);
        track.push(11, &[spec(1, m, [11.4, 4.0, 5.9], 1.0)], 0.55);
        let smooth = FigureMotion { movement: Movement::Smooth, subpixel: true };
        let step = FigureMotion { movement: Movement::Stepped, subpixel: true };
        assert_eq!(track.motion(), smooth);
        let t = 11.6;
        track.frame(11.0, None, &models);
        let (before, _) = track.frame(t, None, &models);
        let f = before.figures[0];
        assert!(!on(f.a.pos[0], 0.5) && !before.whole_pixels);
        assert!(f.b.is_some(), "mid heading blend in smooth steps");
        assert!(track.set_motion(step));
        assert!(!track.set_motion(step), "the same settings again change nothing");
        let (now, _) = track.frame(t, None, &models);
        let g = now.figures[0];
        assert!(on(g.a.pos[0], 0.5) && on(g.a.pos[2], 0.5) && now.whole_pixels, "{g:?}");
        assert!(g.b.is_none(), "the smooth blend under way is dropped, not finished");
        let k = steps_of(g.a.axes, 16);
        assert!((k - k.round()).abs() < 1e-4, "on a step: {k}");
        // Stepped turns snap: a step taken just now (from step 0 at the tick to the one at
        // `t`) leaves nothing for smooth's blend to pick up when it comes back.
        track.frame(11.0, None, &models);
        let (snapped, _) = track.frame(t, None, &models);
        assert!(snapped.figures[0].b.is_none());
        // Subpixel off in smooth: the same glide, at whole pixels, on the step it is on.
        assert!(track.set_motion(FigureMotion { subpixel: false, ..smooth }));
        let (crisp, _) = track.frame(t, None, &models);
        assert!(crisp.whole_pixels && crisp.figures[0].a.pos == f.a.pos);
        assert!(crisp.figures[0].b.is_none(), "no blend back from the step stepped left: {:?}", crisp.figures[0]);
        assert_eq!(crisp.figures[0].a.axes, snapped.figures[0].a.axes, "the step stepped showed");
        assert!(track.set_motion(smooth));
        let (back, _) = track.frame(t + 30.0 / 1000.0, None, &models);
        assert!(!back.whole_pixels && !on(back.figures[0].a.pos[0], 0.5), "back to the glide");
    }

    #[test]
    fn a_pick_finds_the_figure_whose_cell_the_pixel_shows() {
        let mut models = FigureModels::default();
        let m = one_cell(&mut models, 1);
        let mut track = FigureTrack::new(FigureConfig::default(), 16);
        // One cell at x 4.5 (spanning 4..5), y 2..3, z 3..4.
        track.push(0, &[spec(9, m, [4.5, 2.0, 3.5], std::f64::consts::FRAC_PI_2)], 0.0);
        let (_, figures) = track.frame(0.0, None, &models);
        let pick = FigurePick { s: 4, rise: 2, base: 40, width: 16, figures, voxels: models.voxels() };
        // Its front face: columns 16..20, rows base − 3·4 − 3·2 = 22 .. 26.
        assert_eq!(pick.hit(17, 23).map(|h| h.1), Some(9));
        let (z, _) = pick.hit(17, 23).unwrap();
        assert!((z - 3.0).abs() < 1e-4, "it meets the front face at z 3: {z}");
        // Its cap: the rise rows above the front face.
        assert_eq!(pick.hit(17, 21).map(|h| h.1), Some(9));
        assert_eq!(pick.hit(21, 23), None, "the next column");
        assert_eq!(pick.hit(17 + 64, 23).map(|h| h.1), Some(9), "round the ring");
        assert_eq!(pick.nearest(22, 24, 5.0), Some(9));
        assert_eq!(pick.nearest(30, 24, 5.0), None);
    }

    /// FIGURE-PICK: a pick of `specs` (each a one-cell figure at its spec's place, or with
    /// `cells` its model's cells) on a ring `width` wide, and a projector looking along +z:
    /// 10 px a voxel, x from picture x 50, y up from picture y 100, depth = z.
    fn screen_pick(cells: &[[i32; 3]], specs: &[(u64, [f64; 3], f64)], width: u32) -> FigurePick {
        let mut models = FigureModels::default();
        let cells: Vec<Cell> = cells
            .iter()
            .map(|&offset| Cell { offset, paint: Paint::Flat, class: CLASS_NONE, head: false, glyph: 0, bone: 0 })
            .collect();
        let m = models.intern(77, || (cells, 0)).unwrap();
        let mut track = FigureTrack::new(FigureConfig::default(), width);
        let specs: Vec<Spec> = specs.iter().map(|&(id, pos, h)| spec(id, m, pos, h)).collect();
        track.push(0, &specs, 0.0);
        let (_, figures) = track.frame(0.0, None, &models);
        FigurePick { s: 4, rise: 2, base: 40, width, figures, voxels: models.voxels() }
    }

    fn along_z(p: [f32; 3]) -> Option<([f32; 2], f32)> {
        Some(([50.0 + p[0] * 10.0, 100.0 - p[1] * 10.0], p[2]))
    }

    /// A cursor on a body cell far from the anchor picks the figure; one between two cells,
    /// further than the reach from each, picks nothing; a cell behind the surface does not pick.
    #[test]
    fn a_screen_pick_takes_any_body_cell_within_reach_and_none_behind_the_surface() {
        // Facing +x (a quarter turn from +z): cells at the anchor and four voxels ahead.
        let pick = screen_pick(&[[0, 0, 0], [4, 0, 0]], &[(5, [10.0, 2.0, 5.0], std::f64::consts::FRAC_PI_2)], 64);
        let reach = |_: f32| 6.0;
        let all = |_: f32| true;
        // The far cell's centre: (14, 2.5, 5) → (190, 75).
        assert_eq!(pick.near_on_screen(10.0, (190.0, 75.0), along_z, reach, all, |_, _| true), Some(5));
        assert_eq!(pick.near_on_screen(10.0, (195.0, 78.0), along_z, reach, all, |_, _| true), Some(5), "within the reach");
        assert_eq!(pick.near_on_screen(10.0, (170.0, 75.0), along_z, reach, all, |_, _| true), None, "two voxels from each cell");
        assert_eq!(pick.near_on_screen(10.0, (190.0, 75.0), along_z, reach, |d| d <= 4.0, |_, _| true), None, "behind the surface at depth 4");
        assert_eq!(pick.near_on_screen(10.0, (190.0, 75.0), |_| None, reach, all, |_, _| true), None, "behind the camera");
        // The cull sees the figure's sphere in the world, round both its cells.
        let around = |c: [f32; 3], r: f32| {
            for cell in [[10.0f32, 2.5, 5.0], [14.0, 2.5, 5.0]] {
                let d = (0..3).map(|i| (cell[i] - c[i]).powi(2)).sum::<f32>().sqrt();
                assert!(d <= r + 1e-3, "the sphere ({c:?}, {r}) misses the cell {cell:?}");
            }
            true
        };
        assert_eq!(pick.near_on_screen(10.0, (190.0, 75.0), along_z, reach, all, around), Some(5));
        assert_eq!(pick.near_on_screen(10.0, (190.0, 75.0), along_z, reach, all, |_, _| false), None, "culled");
        // Legs either side of the anchor and none on it: the anchor itself still picks.
        let legs = screen_pick(&[[3, 0, 0], [-3, 0, 0]], &[(6, [10.0, 2.0, 5.0], std::f64::consts::FRAC_PI_2)], 64);
        assert_eq!(legs.near_on_screen(10.0, (150.0, 75.0), along_z, reach, all, |_, _| true), Some(6), "at the anchor");
        assert_eq!(legs.near_on_screen(10.0, (165.0, 75.0), along_z, reach, all, |_, _| true), None, "between the anchor and a leg");
    }

    /// REMAINS-MODEL: **a dead body's figure is never picked** and does not hide a living one
    /// behind it: the ray, the nearest cell and the screen pick all pass through it to the
    /// animal behind, or to nothing; `animal_at` does not find it.
    #[test]
    fn a_pick_passes_through_a_dead_body_to_the_animal_behind() {
        let body = REMAINS_KEY | 4;
        // The body at z 3..4, y 2..3; a living animal (4) behind it at z 6..7, y 1..2, where
        // the same pixel's ray (down half a voxel a voxel deep) meets it.
        let pick = screen_pick(&[[0, 0, 0]], &[(body, [4.5, 2.0, 3.5], 0.0), (4, [4.5, 1.0, 6.5], 0.0)], 16);
        assert_eq!(pick.figures.len(), 2, "fixture: both drawn");
        // The column of x 4..5; the ray first meets the body's front face.
        let (z, id) = pick.hit(17, 23).expect("the animal behind");
        assert_eq!(id, 4, "the ray names the animal behind the body");
        assert!(z > 5.0, "met at the animal's face, past the body: {z}");
        assert_eq!(pick.nearest(17, 23, 50.0), Some(4));
        assert_eq!(pick.near_on_screen(4.5, (95.0, 75.0), along_z, |_| 12.0, |_| true, |_, _| true), Some(4));
        assert!(pick.animal_at(body).is_none() && pick.animal_at(4).is_some());
        // The body alone: nothing.
        let alone = screen_pick(&[[0, 0, 0]], &[(body, [4.5, 2.0, 3.5], 0.0)], 16);
        assert_eq!((alone.hit(17, 23), alone.nearest(17, 23, 50.0)), (None, None));
        assert_eq!(alone.near_on_screen(4.5, (95.0, 75.0), along_z, |_| 12.0, |_| true, |_, _| true), None);
    }

    /// Of two figures within reach, the one whose cell lands nearer the cursor; at the same
    /// picture point, the one nearer the camera.
    #[test]
    fn a_screen_pick_takes_the_nearest_cell_then_the_nearer_figure() {
        let pick = screen_pick(&[[0, 0, 0]], &[(1, [10.0, 2.0, 9.0], 0.0), (2, [10.0, 2.0, 5.0], 0.0), (3, [11.0, 2.0, 12.0], 0.0)], 64);
        let (reach, all) = (|_: f32| 12.0, |_: f32| true);
        // Figures 1 and 2 both land on (150, 75); figure 3 on (160, 75).
        assert_eq!(pick.near_on_screen(10.0, (150.0, 75.0), along_z, reach, all, |_, _| true), Some(2), "the nearer of two at one point");
        assert_eq!(pick.near_on_screen(10.0, (158.0, 75.0), along_z, reach, all, |_, _| true), Some(3), "the cell nearer the cursor");
    }

    /// Round the ring: a figure just across the seam from the focus is taken on the focus's
    /// lap, so it lands beside the focus, not a ring away.
    #[test]
    fn a_screen_pick_takes_each_figure_on_the_lap_nearest_the_focus() {
        let pick = screen_pick(&[[0, 0, 0]], &[(4, [15.5, 2.0, 5.0], 0.0)], 16);
        let (reach, all) = (|_: f32| 3.0, |_: f32| true);
        // Seen from x 0.5, its lap is at x −0.5: picture x 45.
        assert_eq!(pick.near_on_screen(0.5, (45.0, 75.0), along_z, reach, all, |_, _| true), Some(4));
        assert_eq!(pick.near_on_screen(0.5, (205.0, 75.0), along_z, reach, all, |_, _| true), None, "not on the far lap");
        assert_eq!(pick.near_on_screen(15.0, (205.0, 75.0), along_z, reach, all, |_, _| true), Some(4), "seen from its own side");
    }
}

#[cfg(test)]
#[path = "rider_tests.rs"]
mod rider_tests;
/// REMAINS-MODEL: a dead body drawn as its lineage's model lying on its side, faded.
#[cfg(test)]
#[path = "remains_model_tests.rs"]
mod remains_model_tests;

#[cfg(test)]
#[path = "colony_render_tests.rs"]
mod colony_render_tests;

#[cfg(test)]
#[path = "rig_states_tests.rs"]
mod rig_states_tests;

#[cfg(test)]
#[path = "figure_par_tests.rs"]
mod figure_par_tests;

/// PIC-TESTS: the independent pass on the keep by on-screen size (POSE-FAR).
#[cfg(test)]
#[path = "figure_keep_indep_tests.rs"]
mod figure_keep_indep_tests;

/// PIC-TESTS: the independent pass on the parallel walk (POSE-PAR).
#[cfg(test)]
#[path = "figure_par_indep_tests.rs"]
mod figure_par_indep_tests;

#[cfg(test)]
mod action_reach_tests {
    use super::*;

    /// An idle action (RIG-STATES round 5) never grows a figure's tile: the frondgrazer's
    /// and the loftstrider's actions, with the idle breath on top, stay inside the tile
    /// their states' clips size, so the tile (and every frame drawn without the action) is
    /// what it was without them.
    #[test]
    fn an_idle_action_stays_inside_the_figures_tile() {
        let root = crate::manifest_dir().join("../../assets/voxel-models");
        for voxel_m in [0.125, 0.25] {
            let lib = ModelLibrary::load(&root, voxel_m).expect("the baked library");
            for founder in [Founder::Browser, Founder::Loftstrider] {
                let rig = lib.rig(founder).expect("its rig").clone();
                assert!(!rig.actions().is_empty(), "{founder:?}: idle actions");
                let model = lib.animal(founder).expect("its model");
                for (bin, b) in model.bins.iter().enumerate() {
                    let (cells, _) = baked(&b.cells, None, Some((&rig, bin)));
                    let mut models = FigureModels::default();
                    let id = models.intern_rigged(1, Some((rig.clone(), bin)), || (cells.clone(), 0)).unwrap();
                    let info = models.info(id);
                    let with = rig_reach(&cells, info.centre, &rig, bin, true);
                    let breath = idle::BREATH_AMP_VOXELS;
                    assert!(with + breath <= info.radius, "{founder:?} bin {bin}: {with} + {breath} > {}", info.radius);
                }
            }
        }
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Spec {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "palette"), &self.palette);
        r.vec(&child(path, "clips"), &self.clips);
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for FigureModels {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "models"), &self.models);
        crate::memory::map(r, &child(path, "by_key.payload_lower_bound"), &self.by_key);
        if r.shared(std::sync::Arc::as_ptr(&self.voxels)) {
            r.vec(&child(path, "voxels"), &self.voxels);
        }
        for v in &self.models {
            v.rig.heap_bytes(r, &child(path, "models.rig"));
            r.vec(&child(path, "models.paints"), &v.paints);
            r.vec(&child(path, "models.action_tracks"), &v.action_tracks);
        }
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for FigureTrack {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "live"), &self.live);
        crate::memory::map(r, &child(path, "slots.payload_lower_bound"), &self.slots);
        r.vec(&child(path, "order"), &self.order);
        for out in &self.outs {
            r.vec(&child(path, "outs.figures"), &out.figures);
            r.vec(&child(path, "outs.palette"), &out.palette);
            r.vec(&child(path, "outs.bones"), &out.bones);
            r.vec(&child(path, "outs.picks"), &out.picks);
            r.vec(&child(path, "outs.unposed"), &out.unposed);
            r.vec(&child(path, "outs.upd"), &out.upd);
        }
        for snap in [&self.prev, &self.cur].into_iter().flatten() {
            r.vec(&child(path, "snap.specs"), &snap.specs);
            for spec in &snap.specs {
                spec.heap_bytes(r, &child(path, "snap.specs.items"));
            }
            crate::memory::map(
                r,
                &child(path, "snap.index.payload_lower_bound"),
                &snap.index,
            );
        }
        for live in &self.live {
            live.last.heap_bytes(r, &child(path, "live.last"));
            if let Some((_, palette, _)) = &live.swap {
                r.vec(&child(path, "live.swap"), palette);
            }
        }
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for FigurePick {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "figures"), &self.figures);
        if r.shared(std::sync::Arc::as_ptr(&self.voxels)) {
            r.vec(&child(path, "voxels"), &self.voxels);
        }
    }
}

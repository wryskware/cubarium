//! **The parameter registry** (`design/ecology-parameter-registry-2026-09-28.md` §1–§2,
//! package R1): every number a config struct carries, declared once as a [`Row`] keyed
//! by its path, and generic code over those rows instead of hand-written code per field.
//!
//! - **Paths** are the serialized config's own keys joined by dots under a root —
//!   `world.climate.dry_gap_min_s`, `flora.springturf.hop`,
//!   `fauna.founders.frondgrazer.core.maintenance_per_s`. An array element is its index,
//!   or a name where the registry gives the array's elements names (the founders by
//!   lineage, the yields by food). A row's path may use `*` for any one segment, so one
//!   row covers a field wherever its struct is mounted.
//! - **Get and set** go through the config's serialized TOML value: serialize, read or
//!   replace the leaf, deserialize. Config time only; nothing here is on a tick.
//! - **Validation** is each row's [`Range`] over every numeric leaf, plus the few
//!   cross-field rules each crate keeps by hand.
//! - **Rescale** to a voxel size multiplies each leaf by its row's [`Scale`] tag.
//! - **The dump** lists every leaf with its value, unit and range.
//!
//! Each crate owns its table: `cubarium_voxel::registry::world()`,
//! `cubarium_voxel_flora::registry()`, `cubarium_voxel_fauna::registry()`.

use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;
use serde::de::DeserializeOwned;
use toml::Value;

/// Thin water on ground, `[water]`, for both GPU cameras. Presentation only.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WaterFilmConfig {
    /// **Thin water** (WATER-FADE, Wrysk 2026-10-19: "thin water fades in with depth"). A
    /// water cell standing on solid ground is a film as deep as its water; falling water and
    /// water over water keep their full surface (the GPU tiers only; the CPU renderer draws
    /// every water cell's surface). Its **wet darkening**: the
    /// top face under it darkens by up to [`Self::water_film_darken`], ramping (smoothstep)
    /// in from this depth, millimetres, to [`Self::water_film_wet_full_mm`]. Wet ground is
    /// darker because water fills the surface pores and wraps the grains: light that would
    /// scatter straight back out is refracted in and partly trapped by internal reflection
    /// at the water's surface, so less diffuse light leaves. `0`: any water at all starts it.
    pub water_film_wet_from_mm: f32,
    /// The depth, millimetres, by which a film's wet darkening is full: about where a film
    /// covers the grains' tops and the surface looks soaked through.
    pub water_film_wet_full_mm: f32,
    /// How much a fully wet film darkens the top face under it, `0..1` (it multiplies the
    /// face by `1 − this`): wet soils keep roughly half to three quarters of their dry
    /// albedo, and the ground here already darkens with its pore water (`present::WET`).
    /// `0`: no darkening (the picture before WATER-FADE).
    pub water_film_darken: f32,
    /// The depth, millimetres, from which a film's **surface** grows in: its skin colour, its
    /// Fresnel mirror, foam, glints and rain rings, ramping (smoothstep) to full at
    /// [`Self::water_film_full_mm`]. Under it a film is broken by the grains and turf poking
    /// through and has no continuous surface to reflect.
    pub water_film_skin_from_mm: f32,
    /// The depth, millimetres, by which a film's surface is the lake's: smooth and unbroken
    /// enough to mirror like open water. With [`Self::water_film_skin_from_mm`] also `0`,
    /// every water cell has its full surface (the picture before WATER-FADE).
    pub water_film_full_mm: f32,
}

impl Default for WaterFilmConfig {
    fn default() -> Self {
        Self { water_film_wet_from_mm: 0.0, water_film_wet_full_mm: 0.5,
            water_film_darken: 0.3, water_film_skin_from_mm: 2.0, water_film_full_mm: 30.0 }
    }
}

/// The shared depth-fade knobs (WATER-FADE); their names and units match the original branch.
pub fn water_film() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("water", vec![
        Row::new("water.water_film_wet_from_mm", "mm", Range::nonneg(), "wet-ground darkening begins at this depth"),
        Row::new("water.water_film_wet_full_mm", "mm", Range::nonneg(), "wet-ground darkening reaches full strength at this depth"),
        Row::new("water.water_film_darken", "fraction", Range::closed(0.0, 1.0), "fully wet ground loses this share of its diffuse colour"),
        Row::new("water.water_film_skin_from_mm", "mm", Range::nonneg(), "surface, refraction, mirror and ripples begin at this depth"),
        Row::new("water.water_film_full_mm", "mm", Range::nonneg(), "full water appearance by this depth; zero with skin_from zero disables the fade"),
    ], vec![], vec![]))
}

/// Free-camera water response, `[water.weather]`. Presentation only, never saved state.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WaterWeatherConfig {
    /// Calm breakpoint, units of a dry breeze packet's full peak.
    pub wind_calm: f32,
    /// Lake breakpoint, dry packet peaks; strictly above calm.
    pub wind_lake: f32,
    /// Lively breakpoint, dry packet peaks; strictly above lake. Clamp beyond it.
    pub wind_lively: f32,
    /// Gain on sustained weather wind plus plant gusts, including flutter.
    pub wind_gain: f32,
    /// Wind exponential response time, real seconds between drawn frames.
    pub wind_ease_s: f32,
    /// Falling rain exponential response time, real seconds between drawn frames.
    pub rain_ease_s: f32,
    /// Added fractional ripple slope at full falling rain (rings' density, 0..1).
    pub rain_roughness: f32,
    /// Multiplier on existing rain rings; their density follows falling rain.
    pub ring_gain: f32,
}

impl Default for WaterWeatherConfig {
    fn default() -> Self {
        Self { wind_calm: 0.0, wind_lake: 0.5, wind_lively: 1.0, wind_gain: 1.0,
            wind_ease_s: 1.5, rain_ease_s: 2.0, rain_roughness: 0.35, ring_gain: 1.0 }
    }
}

pub fn water_weather() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("water", vec![
        Row::new("water.weather.wind_calm", "dry peak", Range::nonneg(), "calm anchor breeze strength"),
        Row::new("water.weather.wind_lake", "dry peak", Range::positive(), "lake anchor breeze strength"),
        Row::new("water.weather.wind_lively", "dry peak", Range::positive(), "lively anchor breeze strength; clamp above this"),
        Row::new("water.weather.wind_gain", "factor", Range::nonneg(), "gain on sustained weather wind plus plant gusts"),
        Row::new("water.weather.wind_ease_s", "s", Range::positive(), "wind response time in presentation wall seconds"),
        Row::new("water.weather.rain_ease_s", "s", Range::positive(), "falling rain response time in presentation wall seconds"),
        Row::new("water.weather.rain_roughness", "fraction", Range::nonneg(), "extra slope at full rain-ring density"),
        Row::new("water.weather.ring_gain", "factor", Range::nonneg(), "rain ring strength; density follows rainfall"),
    ], vec![], vec![]))
}

/// The painted meadow's wind, `[render.meadow]` (GRASS-5). Presentation only, never saved.
/// Wrysk, 2026-12-04: "wind strength should vary based on weather" and the meadow should
/// show "the lightness sheen that we observed from zelda".
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MeadowWindConfig {
    /// Grass wind strength at the weather's calm anchor (`[water.weather] wind_calm`): an
    /// idle sway, above zero so a calm meadow still breathes.
    pub strength_calm: f32,
    /// Strength at the lake anchor (a breezy day).
    pub strength_breezy: f32,
    /// Strength at the lively anchor and beyond.
    pub strength_lively: f32,
    /// The sheen: how far a bent blade lifts toward its own lighter, paler tone, per unit
    /// of its displacement (the lean of a unit-strength gust crest), so it follows the gusts
    /// and grows with the weather through the displacement alone. `0`: no sheen.
    pub sheen: f32,
    /// The sheen's lighter tone: the grass's own colour times `1 + sheen_lift`.
    pub sheen_lift: f32,
    /// The sheen's paleness: the share of the way toward the colour's own grey.
    pub sheen_desaturate: f32,
    /// COVER-MERGE: the sheen's soft ceiling. Up to a unit lean (a breezy gust crest) the
    /// sheen is exactly `sheen` times the lean; beyond, it eases toward this with no step, so
    /// lively gusts saturate instead of clipping to near-white. Wrysk, 2026-12-04, on gains
    /// 0.5 | 0.65 | 0.8 at breezy: "in mid weather id opt for the highest gain probably".
    pub sheen_ceiling: f32,
    /// COVER-WIRE: the game draws springturf, velvetpad and stonecushion with the accepted
    /// ground-cover looks (the AG-8 meadow blades with their gusts and sheen, the AM-4 and
    /// SC-4-large moss bricks and their mid and far levels, and their ground paint), fed from
    /// the live flora field, instead of today's tufts. Off: exactly today's picture.
    pub cover_looks: bool,
    /// FAR-LOOKS: output pixels per world voxel below which ground-cover bricks switch from
    /// half-voxel tufts to coarser one-voxel blocks (`0` off: the three base levels alone). On at
    /// 8 since 2026-12-13 (Wrysk's pick from side-by-side sheets): it halves the ground cover's
    /// triangles in the forest and shows only with the camera pulled out.
    pub cover_far_px: f32,
    /// COVER-DRAPE (Wrysk chose hang, 2026-12-14): the ground cover
    /// of a tread drawn down over the one-voxel riser below its edge, where soil holds at that
    /// riser (`VoxelView::soil_holds`, the latticevine's rule), so a gentle slope's steps stop
    /// reading as bare stripes. The riser takes the tread's own cover, at its density and
    /// state. Drawing only, with `cover_looks` on; walls are left as they are.
    pub cover_drape: CoverDrape,
}

/// COVER-DRAPE (`[render.meadow] cover_drape`): how a tread's ground cover is drawn over the
/// riser below its edge where soil holds there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverDrape {
    /// Not drawn: the risers bare, the picture before the drape.
    Off,
    /// **The default** (Wrysk 2026-12-14). The tread's blades bent over the lip, hanging down the riser to lengths set by the
    /// tread's own cover height (a ragged fringe; a grazed tread a short one).
    #[default]
    Hang,
    /// The tread's cover folded down over the lip onto the riser, standing out from the face
    /// and turning up at the tips (a bank grown over).
    Fold,
}

impl CoverDrape {
    pub fn name(self) -> &'static str {
        match self { Self::Off => "off", Self::Hang => "hang", Self::Fold => "fold" }
    }
}

impl Default for MeadowWindConfig {
    fn default() -> Self {
        Self { strength_calm: 0.4, strength_breezy: 1.0, strength_lively: 2.0,
            sheen: 0.8, sheen_lift: 0.5, sheen_desaturate: 0.3, sheen_ceiling: 0.9, cover_looks: true,
            cover_far_px: 8.0, cover_drape: CoverDrape::Hang }
    }
}

/// `[render.meadow]`.
pub fn meadow_wind() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("render", vec![
        Row::new("render.meadow.strength_calm", "x gust", Range::nonneg(), "grass wind strength in calm weather (idle sway)"),
        Row::new("render.meadow.strength_breezy", "x gust", Range::nonneg(), "grass wind strength at the lake (breezy) weather anchor"),
        Row::new("render.meadow.strength_lively", "x gust", Range::nonneg(), "grass wind strength in the liveliest weather; eased with water.weather.wind_ease_s"),
        Row::new("render.meadow.sheen", "per displacement", Range::nonneg(), "light sheen of a bent blade per unit of its lean (a unit-strength gust crest); 0 off"),
        Row::new("render.meadow.sheen_lift", "fraction", Range::nonneg(), "the sheen's tone: the grass colour this much lighter"),
        Row::new("render.meadow.sheen_desaturate", "fraction", Range::fraction(), "the sheen's tone: this share toward the colour's grey"),
        Row::new("render.meadow.sheen_ceiling", "fraction", Range::fraction(), "the most sheen a lean past a unit-strength gust crest eases toward (soft knee)"),
        Row::new("render.meadow.cover_looks", "bool", Range::fraction(), "draw springturf, velvetpad and stonecushion with the accepted grass and moss looks from the live field instead of today's tufts"),
        Row::new("render.meadow.cover_far_px", "px", Range::nonneg(), "output pixels per world voxel below which far ground-cover bricks switch to coarser one-voxel blocks (0 off)"),
        Row::new("render.meadow.cover_drape", "mode (off, hang, fold)", Range::any(), "draw a tread's ground cover down over the riser below its edge where soil holds there (off: bare risers; hang: blades hanging over the lip; fold: the cover folded onto the riser)"),
    ], vec![], vec![]))
}

/// ROCK-BLEND: bare rock's amounts, `[render.rock]`. Presentation only, never saved. Wrysk,
/// 2026-12-05: "toned down cap will be good, and combine some grain lift as well". The look
/// itself is `[render] rock_look` (cap-grain by default) and the strata `[render] rock_strata`
/// (`cubarium_gpu::wgpu_backend::render_core::rock_look`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RockLookConfig {
    /// cap-grain: how far a sky-facing rock top goes from rock's indigo to the pale
    /// lilac-grey cap (linear light). 1 is the old `pale-cap` look.
    pub cap: f32,
    /// cap-grain: each bare rock voxel's tone within +-this share of its colour.
    pub grain: f32,
    /// cap-grain: the share of bare rock voxels drawn as a pale fleck.
    pub flecks: f32,
    /// The strata on rock's sides (when `rock_strata` is not "none"): a seam's or vein's mix
    /// toward its colour; the bands swing their tone by 0.4 of it.
    pub strata: f32,
}

impl Default for RockLookConfig {
    fn default() -> Self {
        Self { cap: 0.4, grain: 0.28, flecks: 0.125, strata: 0.5 }
    }
}

/// `[render.rock]`.
pub fn rock_look() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("render", vec![
        Row::new("render.rock.cap", "fraction", Range::fraction(), "cap-grain: how far bare rock tops go from rock's indigo to the pale lilac-grey cap (1 = the old pale-cap look)"),
        Row::new("render.rock.grain", "fraction", Range::fraction(), "cap-grain: each bare rock voxel's tone within +-this share"),
        Row::new("render.rock.flecks", "fraction", Range::fraction(), "cap-grain: the share of bare rock voxels drawn as a pale fleck"),
        Row::new("render.rock.strata", "fraction", Range::fraction(), "strength of the strata on rock's sides (render.rock_strata)"),
    ], vec![], vec![]))
}

/// How a field follows the world's voxel size ([`Registry::rescale`]). The presets are
/// authored on the reference 0.25 m voxel; `ratio` below is `0.25 / voxel_m`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    /// Not stored in voxel units: rates, fractions, metres, seconds. Untouched.
    None,
    /// A **distance counted in voxels** (a root box, a hop): × `ratio`. A whole-number
    /// field is rounded, and a nonzero one never falls below 1.
    Length,
    /// An **amount per voxel face** (the latticevine's per-face mass and rates):
    /// × `1 / ratio²`, the face's area against the reference face's.
    Area,
    /// An **amount per voxel**: × `1 / ratio³`.
    Volume,
}

impl Scale {
    pub fn name(self) -> &'static str {
        match self {
            Scale::None => "none",
            Scale::Length => "length",
            Scale::Area => "area",
            Scale::Volume => "volume",
        }
    }
}

/// A row's valid interval. NaN is never inside; an infinite end that is closed (`[0, inf]`)
/// admits that infinity, an open one (`[0, inf)`) does not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub lo: f64,
    pub hi: f64,
    /// Whether `lo` itself is excluded.
    pub lo_open: bool,
    /// Whether `hi` itself is excluded.
    pub hi_open: bool,
}

impl Range {
    /// `[lo, hi]`.
    pub const fn closed(lo: f64, hi: f64) -> Range {
        Range { lo, hi, lo_open: false, hi_open: false }
    }
    /// `[0, ∞]`: nonnegative, infinity allowed (the climate's keys, a certain hazard).
    pub const fn nonneg_or_inf() -> Range {
        Range { lo: 0.0, hi: f64::INFINITY, lo_open: false, hi_open: false }
    }
    /// `[-∞, ∞]`: any number but NaN.
    pub const fn any_or_inf() -> Range {
        Range { lo: f64::NEG_INFINITY, hi: f64::INFINITY, lo_open: false, hi_open: false }
    }
    /// `[0, ∞)`: finite and nonnegative, the common floor.
    pub const fn nonneg() -> Range {
        Range { lo: 0.0, hi: f64::INFINITY, lo_open: false, hi_open: true }
    }
    /// `(0, ∞)`: finite and positive.
    pub const fn positive() -> Range {
        Range { lo: 0.0, hi: f64::INFINITY, lo_open: true, hi_open: true }
    }
    /// `[0, 1]`.
    pub const fn fraction() -> Range {
        Range::closed(0.0, 1.0)
    }
    /// `(-∞, ∞)`: any finite number.
    pub const fn any() -> Range {
        Range { lo: f64::NEG_INFINITY, hi: f64::INFINITY, lo_open: true, hi_open: true }
    }
    /// `[lo, ∞)`.
    pub const fn at_least(lo: f64) -> Range {
        Range { lo, hi: f64::INFINITY, lo_open: false, hi_open: true }
    }
    /// The same interval with `lo` excluded.
    pub const fn open_lo(self) -> Range {
        Range { lo_open: true, ..self }
    }
    /// The same interval with `hi` excluded.
    pub const fn open_hi(self) -> Range {
        Range { hi_open: true, ..self }
    }

    /// Whether `v` is inside (never NaN).
    pub fn contains(&self, v: f64) -> bool {
        !v.is_nan()
            && (if self.lo_open { v > self.lo } else { v >= self.lo })
            && (if self.hi_open { v < self.hi } else { v <= self.hi })
    }
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let end = |v: f64| {
            if v == f64::INFINITY {
                "inf".to_string()
            } else if v == f64::NEG_INFINITY {
                "-inf".to_string()
            } else {
                format!("{v}")
            }
        };
        write!(
            f,
            "{}{}, {}{}",
            if self.lo_open { '(' } else { '[' },
            end(self.lo),
            end(self.hi),
            if self.hi_open { ')' } else { ']' }
        )
    }
}

/// A number or switch in a save, retaining every bit of integer knobs and their log entries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KnobNumber {
    Bool(bool),
    Integer(i128),
    Float(f64),
}

impl KnobNumber {
    pub(crate) fn from_cbor(v: &ciborium::Value) -> Option<Self> {
        match v {
            ciborium::Value::Bool(b) => Some(Self::Bool(*b)),
            ciborium::Value::Integer(i) => Some(Self::Integer((*i).into())),
            ciborium::Value::Float(x) => Some(Self::Float(*x)),
            _ => None,
        }
    }

    pub(crate) fn matches(self, other: Self) -> bool {
        match (self, other) {
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Bool(_), _) | (_, Self::Bool(_)) => false,
            (Self::Integer(a), Self::Integer(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => a.to_bits() == b.to_bits(),
            // Previously integer defaults were declared as floats. Convert only in the
            // exact direction. Check the range first so the float-to-integer cast cannot saturate.
            (Self::Integer(i), Self::Float(f)) | (Self::Float(f), Self::Integer(i)) => {
                f.fract() == 0.0 && (i128::MIN as f64..-(i128::MIN as f64)).contains(&f)
                    && f as i128 == i
            }
        }
    }
}

impl std::fmt::Display for KnobNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bool(b) => write!(f, "{b}"),
            Self::Integer(i) => write!(f, "{i}"),
            Self::Float(x) => write!(f, "{x}"),
        }
    }
}

/// One declared parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The full path, root first; `*` stands for any one segment.
    pub path: String,
    /// Its unit, as `parameters.tsv` gives it where it has a row.
    pub unit: &'static str,
    /// The values a config may hold: refused outside it ([`Registry::check`]).
    pub range: Range,
    /// The interval a search may move it over (the audit's `evolve` column), where one
    /// was named. Not a validity bound: today's value may sit outside it.
    pub search: Option<(f64, f64)>,
    /// Whether a search moves it on a log scale.
    pub log: bool,
    /// How it follows the voxel size.
    pub scale: Scale,
    /// Whether the audit marks it for evolution.
    pub evolve: bool,
    /// Whether moving it moves a trained controller's digest (§6).
    pub digest: bool,
    /// Whether the default config may lack it (an `Option` that is `None`, a variant not
    /// taken): such a row matches no default field without being stale.
    pub optional: bool,
    /// The audit's grade, `A`–`D`, or `-`.
    pub grade: &'static str,
    /// Where the value came from: the audit's provenance, or `placeholder`.
    pub provenance: &'static str,
    /// One line on what it is.
    pub what: &'static str,
    /// **Defaults this knob used to have** (SAVE-DEFAULTS, Wrysk 2026-11-30: "yes existing
    /// saves take new defaults"): a saved config whose value here is one of these loads with
    /// the knob's current default ([`crate::savedoc::take_new_defaults`]); any other saved
    /// value is kept. Empty for most rows. See [`Row::retired`].
    retired: Vec<(&'static [&'static str], KnobNumber)>,
}

impl Row {
    /// A row with no search interval, no scale, not evolved, not in a digest, grade `-`,
    /// provenance `placeholder`.
    pub fn new(path: impl Into<String>, unit: &'static str, range: Range, what: &'static str) -> Row {
        Row {
            path: path.into(),
            unit,
            range,
            search: None,
            log: false,
            scale: Scale::None,
            evolve: false,
            digest: false,
            optional: false,
            grade: "-",
            provenance: "placeholder",
            what,
            retired: Vec::new(),
        }
    }
    /// Marked for evolution over `[lo, hi]`.
    pub fn search(mut self, lo: f64, hi: f64) -> Row {
        self.search = Some((lo, hi));
        self.evolve = true;
        self
    }
    /// Marked for evolution, interval left to the search file.
    pub fn evolve(mut self) -> Row {
        self.evolve = true;
        self
    }
    pub fn log(mut self) -> Row {
        self.log = true;
        self
    }
    pub fn scale(mut self, scale: Scale) -> Row {
        self.scale = scale;
        self
    }
    pub fn digest(mut self) -> Row {
        self.digest = true;
        self
    }
    pub fn optional(mut self) -> Row {
        self.optional = true;
        self
    }
    pub fn grade(mut self, grade: &'static str) -> Row {
        self.grade = grade;
        self
    }
    pub fn prov(mut self, provenance: &'static str) -> Row {
        self.provenance = provenance;
        self
    }
    /// **Retire old defaults**: when a knob's default changes and saves holding the old one
    /// should follow, list the old value here (one entry per past default; keep them listed
    /// for as long as saves made under them should load). A saved value equal to one of them
    /// loads as the current default, logged once per load; any other saved value is the
    /// author's or the user's and is kept. A value the user set to exactly a retired default
    /// is indistinguishable from an untouched one and moves too (the owner accepted that).
    /// A retired value equal to the current default changes nothing. Saves and map files
    /// follow; a config TOML that names the value keeps it. Declare it only on a knob a
    /// loaded layer can take changed (the world's: [`crate::World::loaded_knob_admitted`]),
    /// and not on a voxel-scaled row (its saved value is rescaled, so it would not match).
    pub fn retired<T: Copy + Into<ciborium::Value>>(self, old_defaults: &[T]) -> Row {
        self.retired_at(&[], old_defaults)
    }

    /// One key per wildcard, in path order, using the registry's display name (or
    /// the decimal array index for an unnamed element). Calls accumulate past defaults.
    pub fn retired_at<T: Copy + Into<ciborium::Value>>(mut self, keys: &'static [&'static str], old_defaults: &[T]) -> Row {
        for &v in old_defaults {
            let number = KnobNumber::from_cbor(&v.into()).expect("retired defaults must be numbers or switches");
            self.retired.push((keys, number));
        }
        self
    }

    pub fn has_retired_defaults(&self) -> bool {
        !self.retired.is_empty()
    }

    /// Match the wildcard keys after the registry has selected this row.
    fn was_default(&self, path: &str, value: KnobNumber) -> bool {
        self.retired.iter().any(|(keys, old)| {
            old.matches(value) && self.path.split('.').zip(path.split('.'))
                .filter_map(|(pattern, key)| (pattern == "*").then_some(key))
                .eq(keys.iter().copied())
        })
    }
    /// The same row under `prefix` (`"fauna.founders.*.core"` + `"maintenance_per_s"`).
    pub fn under(mut self, prefix: &str) -> Row {
        self.path = format!("{prefix}.{}", self.path);
        self
    }

    /// Whether a concrete path (root first, elements by index or name) is this row's.
    pub fn matches(&self, path: &str) -> bool {
        let mut a = self.path.split('.');
        let mut b = path.split('.');
        loop {
            match (a.next(), b.next()) {
                (None, None) => return true,
                (Some(p), Some(s)) if p == "*" || p == s => continue,
                _ => return false,
            }
        }
    }

    fn wildcards(&self) -> usize {
        self.path.split('.').filter(|s| *s == "*").count()
    }
}

/// Names for an array's elements: `pattern` (root first, `*` allowed) is the array's
/// path, and element `i` may be written `names[i]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Alias {
    pub pattern: String,
    pub names: Vec<&'static str>,
}

/// **A derived field** (registry §4, `derive()`): `field` follows each of its `bases` by
/// ratio, `field = field₀ · Π (base / base₀)^exponent`, where `₀` is the value before the
/// genome. So a gene on a base moves the field with it — walking stays priced against
/// upkeep — and a gene on the field itself multiplies on top (the factor the tie keeps:
/// `motor_factor`). A `*` in `field` stands for one segment; each base names the same
/// segments with its own `*`s, in order. A search frees a tie by its `name`, or every tie
/// on a field by the field's path ([`crate::genome`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Tie {
    pub name: &'static str,
    pub field: String,
    pub bases: Vec<(String, f64)>,
}

impl Tie {
    /// `field` follows `base` one for one.
    pub fn new(name: &'static str, field: impl Into<String>, base: impl Into<String>) -> Tie {
        Tie {
            name,
            field: field.into(),
            bases: vec![(base.into(), 1.0)],
        }
    }
    /// `field` follows `1 / base` (a rate and its time scale).
    pub fn inverse(name: &'static str, field: impl Into<String>, base: impl Into<String>) -> Tie {
        Tie {
            name,
            field: field.into(),
            bases: vec![(base.into(), -1.0)],
        }
    }
}

/// **A named group** a search file may use (registry §3): `@name` as one path segment
/// stands for any of a [`GroupKind::Segment`]'s members (`flora.@photo.foliage_rate`), and
/// `@name` as a whole path for every glob of a [`GroupKind::Paths`] (`@bio_rate`). Groups
/// of one name in several tables are one group.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: &'static str,
    pub kind: GroupKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GroupKind {
    Segment(Vec<String>),
    Paths(Vec<String>),
}

/// One leaf of a [`Registry::dump`].
#[derive(Clone, Debug, PartialEq)]
pub struct DumpLine {
    /// The concrete path, elements by name where they have one.
    pub path: String,
    /// The value as TOML writes it.
    pub value: String,
    /// The row it falls under.
    pub row: Row,
}

/// One crate's table.
#[derive(Clone, Debug)]
pub struct Registry {
    root: &'static str,
    rows: Vec<Row>,
    aliases: Vec<Alias>,
    opaque: Vec<String>,
    /// Subtrees that **have rows but are replaced whole** by a TOML table or a `--set` of
    /// the subtree itself (an enum: the terrain generator, whose variants hold different
    /// fields). A leaf under one is set by its path like any other, once the variant it
    /// belongs to is the one in force.
    whole: Vec<String>,
    /// The derived fields ([`Tie`]) and named groups ([`Group`]) a genome decodes with.
    ties: Vec<Tie>,
    groups: Vec<Group>,
    /// Rows without a `*`, by path; the rest are scanned.
    exact: std::collections::HashMap<String, usize>,
    wild: Vec<usize>,
    /// Each alias pattern split into segments.
    alias_segs: Vec<Vec<String>>,
}

impl Registry {
    /// A table under `root`. `opaque` lists subtrees whose numbers are not registered
    /// here: they are set and replaced whole and validated by their own struct, and no
    /// row is asked of them (none is used now: the world's terrain recipe has rows and is
    /// a [`Registry::with_whole`] subtree).
    pub fn new(root: &'static str, rows: Vec<Row>, aliases: Vec<Alias>, opaque: Vec<String>) -> Registry {
        let mut exact = std::collections::HashMap::new();
        let mut wild = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            for (keys, _) in &row.retired {
                assert_eq!(keys.len(), row.wildcards(), "{} needs one retired-default key per wildcard", row.path);
            }
            assert!(root != "world" || !row.has_retired_defaults() || crate::World::loaded_knob_admitted(&row.path),
                "a loaded world cannot take a retired default for {}", row.path);
            if row.wildcards() == 0 {
                exact.insert(row.path.clone(), i);
            } else {
                wild.push(i);
            }
        }
        let alias_segs = aliases
            .iter()
            .map(|a| a.pattern.split('.').map(str::to_string).collect())
            .collect();
        Registry {
            root,
            rows,
            aliases,
            opaque,
            whole: Vec::new(),
            ties: Vec::new(),
            groups: Vec::new(),
            exact,
            wild,
            alias_segs,
        }
    }

    /// The same table with `whole` subtrees: registered leaves that a TOML file or a set
    /// replaces as one table, because the subtree is an enum whose variants differ
    /// ([`Registry::new`]'s `opaque` registers no row for them at all).
    pub fn with_whole(mut self, whole: Vec<String>) -> Registry {
        self.whole = whole;
        self
    }

    /// The same table with its derived fields.
    pub fn with_ties(mut self, ties: Vec<Tie>) -> Registry {
        self.ties = ties;
        self
    }

    /// The same table with its named groups.
    pub fn with_groups(mut self, groups: Vec<Group>) -> Registry {
        self.groups = groups;
        self
    }

    pub fn ties(&self) -> &[Tie] {
        &self.ties
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Every numeric leaf as [`Registry::numeric_leaves`] lists it, and whether it is a
    /// whole number in the config.
    pub fn typed_leaves(&self, value: &Value) -> Vec<(String, f64, bool)> {
        let mut out = Vec::new();
        self.walk_typed(self.root.to_string(), value, &mut out);
        out
    }

    fn walk_typed(&self, path: String, value: &Value, out: &mut Vec<(String, f64, bool)>) {
        if self.is_opaque(&path) {
            return;
        }
        match value {
            Value::Integer(i) => out.push((self.display(&path), *i as f64, true)),
            Value::Float(x) => out.push((self.display(&path), *x, false)),
            Value::Array(items) => {
                for (i, v) in items.iter().enumerate() {
                    self.walk_typed(format!("{path}.{i}"), v, out);
                }
            }
            Value::Table(t) => {
                for (k, v) in t {
                    self.walk_typed(format!("{path}.{k}"), v, out);
                }
            }
            _ => {}
        }
    }

    /// Whether `path` is exactly one of the whole-replaced subtrees.
    fn is_whole(&self, path: &str) -> bool {
        self.whole.iter().any(|w| w == path)
    }

    pub fn root(&self) -> &'static str {
        self.root
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The row a concrete path falls under: the most specific match (fewest `*`).
    pub fn row_for(&self, path: &str) -> Option<&Row> {
        let shown = self.display(path);
        if let Some(&i) = self.exact.get(&shown) {
            return Some(&self.rows[i]);
        }
        let canon = self.canonical(path);
        self.wild
            .iter()
            .map(|&i| &self.rows[i])
            .filter(|r| r.matches(&shown) || r.matches(&canon))
            .min_by_key(|r| r.wildcards())
    }

    /// Whether this concrete knob once held `value` as a default. Fixed segments of
    /// a row may be indexed or named. Wildcard keys use the element's display name.
    pub fn was_default(&self, path: &str, value: KnobNumber) -> bool {
        self.row_for(path).is_some_and(|row| row.has_retired_defaults() && row.was_default(&self.display(path), value))
    }

    /// Whether `path` lies in an opaque subtree (opaque paths name no aliased element).
    pub fn is_opaque(&self, path: &str) -> bool {
        self.opaque.iter().any(|o| {
            path.strip_prefix(o.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        })
    }

    /// `path` with every named element replaced by its index.
    pub fn canonical(&self, path: &str) -> String {
        self.rename(path, |alias, seg| {
            alias.names.iter().position(|n| *n == seg).map(|i| i.to_string())
        })
    }

    /// `path` with every indexed element that has a name written by it.
    pub fn display(&self, path: &str) -> String {
        self.rename(path, |alias, seg| {
            seg.parse::<usize>()
                .ok()
                .and_then(|i| alias.names.get(i))
                .map(|n| n.to_string())
        })
    }

    fn rename(&self, path: &str, f: impl Fn(&Alias, &str) -> Option<String>) -> String {
        if self.aliases.is_empty() {
            return path.to_string();
        }
        let mut out: Vec<String> = Vec::new();
        for seg in path.split('.') {
            let renamed = self
                .aliases
                .iter()
                .zip(&self.alias_segs)
                .filter(|(_, pat)| {
                    pat.len() == out.len()
                        && pat.iter().zip(&out).all(|(p, s)| p == "*" || p == s)
                })
                .find_map(|(a, _)| f(a, seg));
            out.push(renamed.unwrap_or_else(|| seg.to_string()));
        }
        out.join(".")
    }

    /// Every numeric leaf of a serialized config (the value of `[root]`), root first,
    /// elements by name; opaque subtrees left out.
    pub fn numeric_leaves(&self, value: &Value) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        self.walk(self.root.to_string(), value, &mut out);
        out
    }

    fn walk(&self, path: String, value: &Value, out: &mut Vec<(String, f64)>) {
        if self.is_opaque(&path) {
            return;
        }
        match value {
            Value::Integer(i) => out.push((self.display(&path), *i as f64)),
            Value::Float(x) => out.push((self.display(&path), *x)),
            Value::Array(items) => {
                for (i, v) in items.iter().enumerate() {
                    self.walk(format!("{path}.{i}"), v, out);
                }
            }
            Value::Table(t) => {
                for (k, v) in t {
                    self.walk(format!("{path}.{k}"), v, out);
                }
            }
            _ => {}
        }
    }

    /// Every numeric leaf of `value` has a row and lies in its range.
    pub fn check_value(&self, value: &Value) -> Result<(), String> {
        for (path, v) in self.numeric_leaves(value) {
            let row = self
                .row_for(&path)
                .ok_or_else(|| format!("`{path}` has no row in the parameter registry"))?;
            if !row.range.contains(v) {
                return Err(out_of_range(&path, v, row));
            }
        }
        Ok(())
    }

    /// [`Registry::check_value`] over `cfg`'s serialized value.
    pub fn check<T: Serialize>(&self, cfg: &T) -> Result<(), String> {
        self.check_value(&to_value(cfg)?)
    }

    /// The value at `path` (root first).
    pub fn get<T: Serialize>(&self, cfg: &T, path: &str) -> Result<Value, String> {
        self.get_in(&to_value(cfg)?, path)
    }

    /// [`Registry::get`] in a config already serialized ([`to_value`]), so that many reads
    /// of one config serialize it once.
    pub fn get_in(&self, tree: &Value, path: &str) -> Result<Value, String> {
        let rel = self.relative(path)?;
        lookup(tree, &rel)
            .cloned()
            .ok_or_else(|| unknown(path))
    }

    /// Replace the leaf (or subtree) at `path` with `value` and deserialize; every
    /// numeric leaf it put in place is range-checked. An unknown path is an error naming
    /// it.
    pub fn set<T: Serialize + DeserializeOwned>(
        &self,
        cfg: &mut T,
        path: &str,
        value: Value,
    ) -> Result<(), String> {
        self.apply(cfg, &[(path.to_string(), value)])
    }

    /// [`Registry::set`] for several paths, in order, in one serialize/deserialize pass.
    pub fn apply<T: Serialize + DeserializeOwned>(
        &self,
        cfg: &mut T,
        sets: &[(String, Value)],
    ) -> Result<(), String> {
        if sets.is_empty() {
            return Ok(());
        }
        let mut tree = to_value(cfg)?;
        self.apply_in(&mut tree, sets)?;
        *cfg = from_value(tree)?;
        Ok(())
    }

    /// [`Registry::apply`]'s half before the struct: the sets put in a serialized config
    /// ([`to_value`]) and range-checked. On an error the tree may hold some of the sets.
    pub fn apply_in(&self, tree: &mut Value, sets: &[(String, Value)]) -> Result<(), String> {
        for (path, value) in sets {
            self.put(tree, path, value.clone())?;
        }
        // Range-check what was set, under the paths it was set at, before the struct's
        // own types see it (a -1 in a `u32` is a range refusal, not a serde one).
        for (path, _) in sets {
            let rel = self.relative(path)?;
            if let Some(v) = lookup(tree, &rel) {
                let mut leaves = Vec::new();
                self.walk(self.canonical(path), v, &mut leaves);
                for (leaf, x) in leaves {
                    let row = self.row_for(&leaf).ok_or_else(|| {
                        format!("`{leaf}` has no row in the parameter registry")
                    })?;
                    if !row.range.contains(x) {
                        return Err(out_of_range(&leaf, x, row));
                    }
                }
            }
        }
        Ok(())
    }

    /// Apply a TOML table written under `[root]` — keys are path segments, a nested table
    /// goes one segment deeper, anything else (a number, a string, an array, an opaque
    /// subtree) is the value set at that path.
    pub fn apply_table<T: Serialize + DeserializeOwned>(
        &self,
        cfg: &mut T,
        table: &toml::Table,
    ) -> Result<(), String> {
        let sets = self.flatten(table);
        self.apply(cfg, &sets)
    }

    /// A `[root]` table as `(path, value)` pairs ([`Registry::apply_table`]).
    pub fn flatten(&self, table: &toml::Table) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        self.flatten_into(self.root.to_string(), table, &mut out);
        out
    }

    fn flatten_into(&self, prefix: String, table: &toml::Table, out: &mut Vec<(String, Value)>) {
        for (k, v) in table {
            let path = format!("{prefix}.{k}");
            match v {
                Value::Table(t) if !self.is_opaque(&path) && !self.is_whole(&path) => {
                    self.flatten_into(path, t, out)
                }
                other => out.push((path, other.clone())),
            }
        }
    }

    /// Multiply every leaf whose row has a [`Scale`] tag by that tag's factor for
    /// `ratio` (`0.25 / voxel_m`).
    pub fn rescale<T: Serialize + DeserializeOwned>(&self, cfg: &mut T, ratio: f64) -> Result<(), String> {
        let mut tree = to_value(cfg)?;
        let leaves = self.numeric_leaves(&tree);
        for (path, _) in leaves {
            let Some(row) = self.row_for(&path) else { continue };
            let rel = self.relative(&path)?;
            let Some(leaf) = lookup_mut(&mut tree, &rel) else { continue };
            match (row.scale, &*leaf) {
                (Scale::None, _) => {}
                (Scale::Length, Value::Integer(i)) => {
                    *leaf = Value::Integer(scaled_voxel_distance(*i, ratio));
                }
                (Scale::Length, Value::Float(x)) => *leaf = Value::Float(x * ratio),
                (Scale::Area, Value::Float(x)) => *leaf = Value::Float(x * (1.0 / (ratio * ratio))),
                (Scale::Volume, Value::Float(x)) => {
                    *leaf = Value::Float(x * (1.0 / (ratio * ratio * ratio)))
                }
                (scale, v) => {
                    return Err(format!(
                        "`{path}` is tagged {} but holds {v}, which that tag cannot scale",
                        scale.name()
                    ));
                }
            }
        }
        *cfg = from_value(tree)?;
        Ok(())
    }

    /// Every numeric leaf of `cfg`, with its value and row, in serialized order.
    pub fn dump<T: Serialize>(&self, cfg: &T) -> Result<Vec<DumpLine>, String> {
        let tree = to_value(cfg)?;
        let mut out = Vec::new();
        for (path, _) in self.numeric_leaves(&tree) {
            let row = self
                .row_for(&path)
                .ok_or_else(|| format!("`{path}` has no row in the parameter registry"))?
                .clone();
            let rel = self.relative(&path)?;
            let value = lookup(&tree, &rel).map(|v| v.to_string()).unwrap_or_default();
            out.push(DumpLine { path, value, row });
        }
        // A **mode** row (a choice, not a number: `world.founding.water_preroll`) names a
        // string or boolean leaf; it is listed with its value when the config writes one.
        for row in self.rows.iter().filter(|r| !r.path.contains('*')) {
            let Ok(rel) = self.relative(&row.path) else { continue };
            if let Some(v @ (Value::String(_) | Value::Boolean(_))) = lookup(&tree, &rel) {
                out.push(DumpLine { path: row.path.clone(), value: v.to_string(), row: row.clone() });
            }
        }
        Ok(out)
    }

    /// `path` without the root, elements by index.
    fn relative(&self, path: &str) -> Result<Vec<String>, String> {
        let canon = self.canonical(path);
        let mut segs = canon.split('.');
        if segs.next() != Some(self.root) {
            return Err(format!("`{path}` is not under `{}`", self.root));
        }
        Ok(segs.map(str::to_string).collect())
    }

    /// Put `value` at `path` in `tree`: the path must exist, or end in a key an optional
    /// row (or an opaque subtree's existing parent) allows.
    fn put(&self, tree: &mut Value, path: &str, value: Value) -> Result<(), String> {
        let rel = self.relative(path)?;
        let Some((last, parents)) = rel.split_last() else {
            return Err(unknown(path));
        };
        // An optional row with no `*` may sit in a table its default leaves out (one written
        // only when not default, `[world.exposed_rock]`): its missing parents are made.
        let make_parents = self.row_for(path).is_some_and(|r| r.optional && r.wildcards() == 0);
        let mut node = tree;
        for seg in parents {
            node = match node {
                Value::Table(t) => {
                    if make_parents && !t.contains_key(seg.as_str()) {
                        t.insert(seg.clone(), Value::Table(toml::Table::new()));
                    }
                    t.get_mut(seg.as_str())
                }
                Value::Array(a) => seg.parse::<usize>().ok().and_then(|i| a.get_mut(i)),
                _ => None,
            }
            .ok_or_else(|| unknown(path))?;
        }
        match node {
            Value::Table(t) => {
                let new = match t.get(last.as_str()) {
                    Some(old) => coerce(path, old, value)?,
                    None => {
                        let allowed = self.is_opaque(path)
                            || self
                                .row_for(path)
                                .is_some_and(|r| r.optional);
                        if !allowed {
                            return Err(unknown(path));
                        }
                        value
                    }
                };
                t.insert(last.clone(), new);
            }
            Value::Array(a) => {
                let i: usize = last.parse().map_err(|_| unknown(path))?;
                let old = a.get(i).ok_or_else(|| unknown(path))?;
                let new = coerce(path, old, value)?;
                a[i] = new;
            }
            _ => return Err(unknown(path)),
        }
        Ok(())
    }
}

/// The value cell `design/parameters.md` shows for `row`, from a [`Registry::dump`]: its
/// values joined in full so a change to any element is visible, `(absent)` for none.
pub fn dump_cell(lines: &[DumpLine], row: &Row) -> String {
    let values: Vec<&str> = lines.iter().filter(|l| l.row.path == row.path).map(|l| l.value.as_str()).collect();
    match values.len() {
        0 => "(absent)".to_string(),
        _ => values.join(", "),
    }
}

/// Project the generated parameter tables onto sorted `path<TAB>value` records.
/// A repeated path is allowed in the Markdown only if both cells show the same value.
pub fn defaults_record_from_markdown(markdown: &str) -> Result<String, String> {
    let mut cells = BTreeMap::new();
    for line in markdown.lines().filter_map(|line| line.strip_prefix("| `")) {
        let (path, cells_after_path) = line.split_once("` | ")
            .ok_or_else(|| format!("malformed parameter row: {line}"))?;
        let (value, _) = cells_after_path.split_once(" | ")
            .ok_or_else(|| format!("missing default cell for `{path}`"))?;
        if let Some(prior) = cells.insert(path, value) {
            if prior != value {
                return Err(format!("conflicting default cells for `{path}`: {prior} and {value}"));
            }
        }
    }
    if cells.is_empty() {
        return Err("the parameter dump shows no rows".into());
    }
    let mut record = String::new();
    for (path, value) in cells {
        record.push_str(path);
        record.push('\t');
        record.push_str(value);
        record.push('\n');
    }
    Ok(record)
}

impl Registry {
    /// **Defaults that moved since the defaults record was generated** (SAVE-DEFAULTS'
    /// guard): one line per row whose value cell in `record` differs from `cfg`'s
    /// (the code defaults). A row the record lacks (a new knob) is not listed.
    /// Retuning a default stays one regeneration away; the line asks whether saves holding
    /// the old value should follow ([`Row::retired`]), so a default change cannot reach a
    /// merge without that question showing up.
    pub fn defaults_moved_since<T: Serialize>(&self, cfg: &T, record: &str) -> Result<Vec<String>, String> {
        let lines = self.dump(cfg)?;
        let prefix = format!("{}.", self.root);
        let mut shown = BTreeMap::new();
        for line in record.lines().filter(|line| line.starts_with(&prefix)) {
            let (path, value) = line.split_once('\t')
                .ok_or_else(|| format!("malformed defaults record row: {line}"))?;
            if shown.insert(path, value).is_some() {
                return Err(format!("duplicate defaults record row for `{path}`"));
            }
        }
        if shown.is_empty() {
            return Err(format!("the defaults record shows no row of `{}.*`", self.root));
        }
        let mut out = Vec::new();
        for row in &self.rows {
            let Some(&was) = shown.get(row.path.as_str()) else { continue };
            let now = dump_cell(&lines, row);
            if was == now {
                continue;
            }
            let prior = was.parse::<i128>().map(KnobNumber::Integer).ok()
                .or_else(|| was.parse::<f64>().ok().map(KnobNumber::Float))
                .or_else(|| was.parse::<bool>().ok().map(KnobNumber::Bool));
            let retired = row.wildcards() == 0 && prior.is_some_and(|v| row.was_default(&row.path, v));
            out.push(format!(
                "`{}`: the defaults record shows {was}, the code's default is now {now}: {} then regenerate both outputs \
                 (cargo run -p cubarium-voxel-sim --example params -- --write design/parameters.md)",
                row.path,
                if retired {
                    "saves holding the old value follow (it is a retired default);".to_string()
                } else if row.wildcards() != 0 {
                    "if saves should follow, declare each changed element with `.retired_at(keys, &[old])`;".to_string()
                } else {
                    format!("if saves holding {was} should take the new default, add `.retired(&[{was}])` to its row;")
                }
            ));
        }
        Ok(out)
    }
}

/// `path=value`, the value read as TOML (a bare word is a string).
pub fn parse_set(s: &str) -> Result<(String, Value), String> {
    let (path, raw) = s
        .split_once('=')
        .ok_or_else(|| format!("`{s}` is not path=value"))?;
    let path = path.trim();
    let raw = raw.trim();
    if path.is_empty() {
        return Err(format!("`{s}` names no path"));
    }
    let value = format!("v = {raw}")
        .parse::<toml::Table>()
        .ok()
        .and_then(|mut t| t.remove("v"))
        .unwrap_or_else(|| Value::String(raw.to_string()));
    Ok((path.to_string(), value))
}

/// `cfg` as a TOML value.
pub fn to_value<T: Serialize>(cfg: &T) -> Result<Value, String> {
    Value::try_from(cfg).map_err(|e| format!("cannot serialize the config: {e}"))
}

/// A TOML value as a config.
pub fn from_value<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    value.try_into().map_err(|e: toml::de::Error| e.to_string())
}

fn lookup<'a>(tree: &'a Value, rel: &[String]) -> Option<&'a Value> {
    let mut node = tree;
    for seg in rel {
        node = match node {
            Value::Table(t) => t.get(seg.as_str())?,
            Value::Array(a) => a.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(node)
}

fn lookup_mut<'a>(tree: &'a mut Value, rel: &[String]) -> Option<&'a mut Value> {
    let mut node = tree;
    for seg in rel {
        node = match node {
            Value::Table(t) => t.get_mut(seg.as_str())?,
            Value::Array(a) => a.get_mut(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(node)
}

/// A float field set from an integer is a float; an integer field takes only a whole
/// number.
fn coerce(path: &str, old: &Value, new: Value) -> Result<Value, String> {
    Ok(match (old, new) {
        (Value::Float(_), Value::Integer(i)) => Value::Float(i as f64),
        (Value::Integer(_), Value::Float(x)) => {
            if x.is_finite() && x.fract() == 0.0 && x.abs() < 9.0e15 {
                Value::Integer(x as i64)
            } else {
                return Err(format!("`{path}` takes a whole number, not {x}"));
            }
        }
        (_, new) => new,
    })
}

fn unknown(path: &str) -> String {
    format!("unknown parameter `{path}`: no such field in the config")
}

fn out_of_range(path: &str, v: f64, row: &Row) -> String {
    format!(
        "`{path}` = {v} is outside its range {} ({})",
        row.range, row.unit
    )
}

/// A voxel distance on a finer grid: rounded, and never below one voxel if it was
/// nonzero.
fn scaled_voxel_distance(distance: i64, ratio: f64) -> i64 {
    if distance == 0 {
        return 0;
    }
    (distance as f64 * ratio).round().clamp(1.0, f64::from(u32::MAX)) as i64
}

pub use toml;

/// The world's table (`world.*`): `cubarium_voxel::Config`, its day clock and climate.
pub fn world() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        Registry::new("world", crate::world_rows::rows(), Vec::new(), Vec::new())
            .with_whole(vec!["world.landform".into()])
    })
}

/// Presentation distance-haze defaults, shared by the app and the generated registry dump.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TorusHazeConfig {
    /// Clear horizontal distance from the camera eye, in larger world-widths; haze starts at zero here.
    pub torus_haze_start_worlds: f32,
    /// Width of the fade, in larger world-widths (positive).
    pub torus_haze_ramp_worlds: f32,
    /// Fade exponent: 1 is linear, 2 is quadratic (positive).
    pub torus_haze_curve: f32,
    /// Enable torus distance haze; off also disables the old base haze.
    pub torus_haze_enabled: bool,
}

impl Default for TorusHazeConfig {
    fn default() -> Self {
        Self {
            torus_haze_start_worlds: 1.25,
            torus_haze_ramp_worlds: 1.0,
            torus_haze_curve: 2.0,
            torus_haze_enabled: true,
        }
    }
}

/// The presentation knobs in `[light]` added for torus distance haze.
pub fn torus_haze() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("light", vec![
        Row::new("light.torus_haze_start_worlds", "larger world-widths", Range::nonneg(),
            "torus: clear ground distance from camera eye before haze starts at zero; rings unchanged"),
        Row::new("light.torus_haze_ramp_worlds", "larger world-widths", Range::positive(),
            "torus: fade reaches full at start plus ramp; lap cull shares this limit"),
        Row::new("light.torus_haze_curve", "exponent", Range::positive(),
            "torus: fade exponent; 1 is linear, 2 is quadratic; rings unchanged"),
        Row::new("light.torus_haze_enabled", "bool", Range::fraction(),
            "enable torus distance haze; false disables all torus haze; rings unchanged"),
    ], Vec::new(), Vec::new()))
}

/// HORIZON (Wrysk, 2026-12-05: "lets do A, the horizon"): how a torus's land ends at the draw
/// distance; Wrysk's look call between these.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Horizon {
    /// The picture before HORIZON: the torus haze alone (`torus_haze_*`), no bend.
    Today,
    /// The land fades into the sky behind it over `horizon_band_m` before the distance.
    Haze,
    /// The ground drops away with distance as on a small world (`horizon_curve_m`).
    Curve,
    /// The same on a smaller world (`horizon_deep_curve_m`): the first copy sinks.
    CurveDeep,
    /// The curve with a thin fade (`horizon_limb_m`) at the distance. The default (Wrysk,
    /// 2026-12-06: "curve haze probably").
    #[default]
    CurveHaze,
}

impl Horizon {
    pub const ALL: [Horizon; 5] = [Self::Today, Self::Haze, Self::Curve, Self::CurveDeep, Self::CurveHaze];

    pub fn name(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Haze => "haze",
            Self::Curve => "curve",
            Self::CurveDeep => "curve-deep",
            Self::CurveHaze => "curve-haze",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|h| h.name() == name)
    }
}

/// HORIZON's `[light]` knobs: where a torus's copies stop, how the land ends, and how far the
/// free camera may tilt up to see it. Distances in metres (VIEW-DISTANCE, Wrysk 2026-12-07: the
/// view is fixed in metres, never in map sizes: "96m as the true invariant if voxel size were to
/// change"), ground distance from the camera eye; the world's `voxel_m` turns them into voxels.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HorizonConfig {
    pub horizon: Horizon,
    /// The draw distance, where the haze is full: nothing past it is drawn (positive).
    pub horizon_distance_m: f32,
    /// `haze`: the fade's width before the draw distance.
    pub horizon_band_m: f32,
    /// `curve-haze`: the thin fade's width before the draw distance.
    pub horizon_limb_m: f32,
    /// `curve`, `curve-haze`: the small world's radius.
    pub horizon_curve_m: f32,
    /// `curve-deep`: the smaller world's radius.
    pub horizon_deep_curve_m: f32,
    /// The curves: the play area round the camera's focus that is never bent (the drop is
    /// measured from the focus, beyond this radius).
    pub horizon_flat_m: f32,
    /// The free camera's lowest tilt, degrees below the horizon (negative: above it; 5 before).
    pub camera_pitch_min_deg: f32,
}

impl Default for HorizonConfig {
    fn default() -> Self {
        Self {
            horizon: Horizon::default(),
            // Today's 1.5, 0.5, 0.15, 2.0, 0.75 and 0.25 widths of a 512 map of 0.125 m voxels:
            // the curve-haze default fades from 86.4 m and is full at 96 m.
            horizon_distance_m: 96.0,
            horizon_band_m: 32.0,
            horizon_limb_m: 9.6,
            horizon_curve_m: 128.0,
            horizon_deep_curve_m: 48.0,
            horizon_flat_m: 16.0,
            camera_pitch_min_deg: -10.0,
        }
    }
}

impl HorizonConfig {
    /// Every knob in its registry range, and the fade the chosen land's end uses
    /// (`horizon_band_m` for `haze`, `horizon_limb_m` for `curve-haze`) no longer
    /// than the draw distance `horizon_distance_m`: a longer one would start behind the eye, so
    /// the land would fade from the eye outward.
    pub fn check(&self) -> Result<(), String> {
        horizon().check(self)?;
        let fade = match self.horizon {
            Horizon::Haze => Some(("light.horizon_band_m", self.horizon_band_m)),
            Horizon::CurveHaze => Some(("light.horizon_limb_m", self.horizon_limb_m)),
            Horizon::Today | Horizon::Curve | Horizon::CurveDeep => None,
        };
        match fade {
            Some((key, metres)) if metres > self.horizon_distance_m => Err(format!(
                "`{key}` = {metres} is longer than the draw distance `light.horizon_distance_m` = {} (horizon = \"{}\"); \
                 the fade must end at the draw distance, not start behind the eye",
                self.horizon_distance_m,
                self.horizon.name()
            )),
            _ => Ok(()),
        }
    }
}

/// HORIZON's knobs in `[light]`.
pub fn horizon() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("light", vec![
        Row::new("light.horizon", "mode (today, haze, curve, curve-deep, curve-haze)", Range::any(),
            "torus: how the land ends at the draw distance; today keeps the torus haze alone"),
        Row::new("light.horizon_distance_m", "metres", Range::positive(),
            "torus: draw distance from the camera eye, where the haze is full; nothing past it is drawn (not today)"),
        Row::new("light.horizon_band_m", "metres", Range::nonneg(),
            "haze: the fade's width, ending at the draw distance; no longer than horizon_distance_m"),
        Row::new("light.horizon_limb_m", "metres", Range::nonneg(),
            "curve-haze: the thin fade's width, ending at the draw distance; no longer than horizon_distance_m"),
        Row::new("light.horizon_curve_m", "metres", Range::positive(),
            "curve, curve-haze: radius of the small world the ground bends round"),
        Row::new("light.horizon_deep_curve_m", "metres", Range::positive(),
            "curve-deep: radius of the smaller world"),
        Row::new("light.horizon_flat_m", "metres", Range::nonneg(),
            "curves: radius round the camera's focus left unbent; the drop grows past it"),
        Row::new("light.camera_pitch_min_deg", "degrees", Range::closed(-30.0, 90.0).open_hi(),
            "free camera: lowest tilt below the horizon; negative looks above it (5 before HORIZON)"),
    ], Vec::new(), Vec::new()))
}

/// CLOUDS (Wrysk, 2026-12-06: "include them as actual volumetric objects in the world ... in
/// like a virtual layer above the actual sim volume"): how the clouds are drawn. `blocky` is
/// the default (Wrysk, 2026-12-06: "i like the blocky clouds for the vibes but the shadows look
/// way better off the solid ones": blocky volumes, shadows from the smooth shapes); `sky` is
/// the painted sky's clouds as before; the others are stored cloud cells in a slab above the
/// map, drawn as translucent cubes (CLOUD-VOXELS, Wrysk 2026-12-07: "theyre objects in the sky
/// now").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Clouds {
    /// The painted, drifting clouds in the sky backdrop, as before CLOUDS.
    Sky,
    /// Cloud cells (`clouds_cell` voxels a side) in layers through the slab, drawn as
    /// translucent cubes. The default.
    #[default]
    Blocky,
    /// Thin voxel decks: two sheets one cell thick at two heights in the slab, cut from the
    /// field (big clouds reach the upper sheet), like stacked paper.
    Decks,
}

impl Clouds {
    pub const ALL: [Clouds; 3] = [Self::Sky, Self::Blocky, Self::Decks];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sky => "sky",
            Self::Blocky => "blocky",
            Self::Decks => "decks",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }
}

/// CLOUDS: how the cloud volumes and the camera get along.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloudView {
    /// CLOUDS-R2 (Wrysk, 2026-12-06: "the zoom level before the clouds hide the camera seems
    /// sufficient"): the camera stays under the layer: the free camera's zoom-out and eye stop
    /// just under the clouds' floor while volumes are drawn. The clouds are solid.
    #[default]
    Under,
    /// Clouds hide what is behind them, wherever the camera is (the camera is free).
    Solid,
    /// Clouds between the eye and the camera's focus thin out inside a cone round that line
    /// (`clouds_clear_share` of the picture's half-height), so the play area stays visible;
    /// clouds elsewhere stay solid.
    ClearView,
    /// No cloud volumes drawn (their shadows still, if `clouds_shadow` > 0).
    Off,
}

impl CloudView {
    pub const ALL: [CloudView; 4] = [Self::Under, Self::Solid, Self::ClearView, Self::Off];

    pub fn name(self) -> &'static str {
        match self {
            Self::Under => "under",
            Self::Solid => "solid",
            Self::ClearView => "clear-view",
            Self::Off => "off",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }
}

/// CLOUDS-R2: what the ground's cloud shadows are cast from, whatever the look (Wrysk,
/// 2026-12-06: "i like the blocky clouds for the vibes but the shadows look way better off the
/// solid ones").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloudShadowFrom {
    /// The cells' columns filtered between them: soft-edged shapes.
    #[default]
    Smooth,
    /// The cells' columns as they stand: hard-edged square shadows.
    Cells,
}

impl CloudShadowFrom {
    pub const ALL: [CloudShadowFrom; 2] = [Self::Smooth, Self::Cells];

    pub fn name(self) -> &'static str {
        match self {
            Self::Smooth => "smooth",
            Self::Cells => "cells",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }
}

/// CLOUDS: the weather the clouds are drawn for. `live` follows the world's weather; the others
/// hold the sky's cloud cover and storm at a preset (the sky's colours with them; rain and fog
/// stay the world's), for looking at a trial.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloudWeather {
    #[default]
    Live,
    Clear,
    Patchy,
    Overcast,
    Storm,
}

impl CloudWeather {
    pub const ALL: [CloudWeather; 5] = [Self::Live, Self::Clear, Self::Patchy, Self::Overcast, Self::Storm];

    pub fn name(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Clear => "clear",
            Self::Patchy => "patchy",
            Self::Overcast => "overcast",
            Self::Storm => "storm",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// The cloud cover and storm (0..1 each) this preset holds; `None` follows the world.
    pub fn forced(self) -> Option<[f32; 2]> {
        match self {
            Self::Live => None,
            Self::Clear => Some([0.0, 0.0]),
            Self::Patchy => Some([0.4, 0.0]),
            Self::Overcast => Some([0.92, 0.0]),
            Self::Storm => Some([1.0, 1.0]),
        }
    }
}

/// CLOUDS' `[render]` knobs: the look, the slab the volumes live in, their shadows and how they
/// treat the camera. Heights in voxels.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CloudsConfig {
    pub clouds: Clouds,
    /// The slab's floor, voxels above the map's top.
    pub clouds_base: f32,
    /// The slab's thickness, voxels.
    pub clouds_thickness: f32,
    /// The noise's largest feature, voxels (a cloud is about half this across).
    pub clouds_size: f32,
    /// `blocky`, `decks`: a cloud cell's side, voxels (the slab holds thickness / cell layers).
    pub clouds_cell: f32,
    /// CLOUD-VOXELS: how much of what is behind it each drawn cloud face covers (a look through
    /// n layers of cells crosses n + 1 faces): at a middling density; CLOUD-VOXELS-LOOK: less
    /// at a cloud's thin edges, more in its dense middle.
    pub clouds_opacity: f32,
    /// CLOUD-VOXELS (Wrysk, 2026-12-07): how strongly the cloud faces turned toward a low sun
    /// take its colour at dusk and dawn (the clouds' shading only; nothing else is lit).
    pub clouds_glow: f32,
    /// CLOUD-VOXELS (Wrysk, 2026-12-07: "some glow with color all teh way through"): how far
    /// the glow reaches into a cloud, in cells toward the sun (31 or more: every cloud glows
    /// all the way through).
    pub clouds_glow_reach: f32,
    /// How dark a cloud's shadow makes the ground by full day (0: no shadows).
    pub clouds_shadow: f32,
    /// What the shadows are cast from.
    pub clouds_shadow_from: CloudShadowFrom,
    pub clouds_view: CloudView,
    /// `clear-view`: the clear cone's radius, a share of the picture's half-height.
    pub clouds_clear_share: f32,
    /// Past the clouds' reach (the land's full haze distance, `light.horizon_distance_m`: the
    /// clouds keep no distance of their own) the field goes on as a far deck in the sky (flat
    /// land ends only: under the curve the clouds sink to the horizon); off leaves clear sky
    /// past the last volume.
    pub clouds_far: bool,
    pub clouds_weather: CloudWeather,
}

impl Default for CloudsConfig {
    fn default() -> Self {
        Self {
            clouds: Clouds::default(),
            clouds_base: 8.0,
            clouds_thickness: 48.0,
            clouds_size: 160.0,
            clouds_cell: 4.0,
            clouds_opacity: 0.41,
            clouds_glow: 0.8,
            clouds_glow_reach: 6.0,
            clouds_shadow: 0.5,
            clouds_shadow_from: CloudShadowFrom::default(),
            clouds_view: CloudView::default(),
            clouds_clear_share: 0.6,
            clouds_far: true,
            clouds_weather: CloudWeather::default(),
        }
    }
}

/// CLOUDS' knobs in `[render]`.
pub fn clouds() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("render", vec![
        Row::new("render.clouds", "mode (sky, blocky, decks)", Range::any(),
            "how clouds are drawn: sky keeps the painted clouds; the others are cloud cells over the map"),
        Row::new("render.clouds_base", "voxels", Range::nonneg(),
            "the cloud slab's floor above the map's top"),
        Row::new("render.clouds_thickness", "voxels", Range::positive(),
            "the cloud slab's thickness"),
        Row::new("render.clouds_size", "voxels", Range::positive(),
            "the cloud field's largest feature (a cloud is about half this across)"),
        Row::new("render.clouds_cell", "voxels", Range::positive(),
            "blocky, decks: a cloud cell's side (the slab holds thickness / cell layers)"),
        Row::new("render.clouds_opacity", "fraction", Range::fraction(),
            "how much of what is behind it each cloud face covers at a middling density (less at thin edges, more in dense middles); a look through n layers crosses n + 1"),
        Row::new("render.clouds_glow", "fraction", Range::fraction(),
            "how strongly cloud faces turned toward a low sun take its colour at dusk and dawn; 0 none"),
        Row::new("render.clouds_glow_reach", "cells", Range::nonneg(),
            "how far the sunset glow reaches into a cloud toward the sun; thinner clouds glow all through (31+: all)"),
        Row::new("render.clouds_shadow", "fraction", Range::fraction(),
            "how dark a cloud's shadow makes the ground at full day; 0 no shadows"),
        Row::new("render.clouds_shadow_from", "mode (smooth, cells)", Range::any(),
            "what the ground's cloud shadows are cast from: the smooth shapes or the cells"),
        Row::new("render.clouds_view", "mode (under, solid, clear-view, off)", Range::any(),
            "under keeps the camera under the clouds; solid lets it rise through; off draws no volumes"),
        Row::new("render.clouds_clear_share", "fraction", Range::positive(),
            "clear-view: the clear cone's radius, a share of the picture's half-height"),
        Row::new("render.clouds_far", "bool", Range::fraction(),
            "past the reach the field goes on as a far deck in the sky (flat land ends)"),
        Row::new("render.clouds_weather", "mode (live, clear, patchy, overcast, storm)", Range::any(),
            "live follows the world; the others hold the clouds and sky at a preset (rain stays live)"),
    ], Vec::new(), Vec::new()))
}

/// NIGHT-LIGHT's `[light]` strengths: the night's light from the sky. The defaults are today's
/// night (the renderer's `weather::MOON` and `weather::NIGHT_AMBIENT`; the desktop config's
/// own default is checked against them). `night_direct_colour` is an sRGB byte triple, so its
/// range is its type's.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NightLightConfig {
    /// The night's directional light (today a moon), a share of the sun's strength.
    pub night_direct: f32,
    /// The ambient light at night, a share of the day's.
    pub night_ambient: f32,
}

impl Default for NightLightConfig {
    fn default() -> Self {
        Self { night_direct: 0.3, night_ambient: 0.34 }
    }
}

impl NightLightConfig {
    /// Every knob in its registry range.
    pub fn check(&self) -> Result<(), String> {
        night_light().check(self)
    }
}

/// NIGHT-LIGHT's strengths in `[light]`.
pub fn night_light() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("light", vec![
        Row::new("light.night_direct", "share of the sun's strength", Range::nonneg(),
            "night: the directional light (today's moon); 0 none"),
        Row::new("light.night_ambient", "share of the day's ambient", Range::nonneg(),
            "night: the ambient light from the sky; 0 none (the glowing things' light still adds)"),
    ], Vec::new(), Vec::new()))
}

/// REAL-LIGHT's `[light]` numbers (Wrysk, 2026-12-07, "do A": sunlight becomes real light,
/// behind `[light] model = "real"`). Interim: Wrysk picks the colours and strengths from
/// pictures. The renderer's `cubarium_gpu::weather::RealLight` holds the same defaults (the
/// desktop config's tests check them). `model` and the colours (`real_sun_colour`,
/// `winter_sun_colour`, `winter_sky_colour`: sRGB byte triples) are not numbers and are not
/// here.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RealLightConfig {
    pub real_sun: f32,
    pub real_sky: f32,
    pub real_air: [f32; 3],
    pub real_balance: f32,
    pub real_sky_scatter: f32,
    pub winter_tint: f32,
    pub winter_span_deg: f32,
    pub winter_sky_gain: f32,
    pub exposure_key: f32,
    pub exposure_adapt: f32,
    pub exposure_min: f32,
    pub exposure_max: f32,
    pub exposure_adapt_s: f32,
    pub tone_start: f32,
    pub tone_desaturate: f32,
}

impl Default for RealLightConfig {
    fn default() -> Self {
        Self {
            real_sun: 1.0,
            real_sky: 0.6,
            real_air: [0.2, 0.45, 0.8],
            real_balance: 1.0,
            real_sky_scatter: 0.03,
            winter_tint: 0.4,
            winter_span_deg: 20.0,
            winter_sky_gain: 1.0,
            exposure_key: 1.6,
            exposure_adapt: 0.75,
            exposure_min: 0.25,
            exposure_max: 4.0,
            exposure_adapt_s: 2.0,
            tone_start: 0.76,
            tone_desaturate: 0.15,
        }
    }
}

impl RealLightConfig {
    /// Every knob in its registry range.
    pub fn check(&self) -> Result<(), String> {
        real_light().check(self)?;
        if self.exposure_max < self.exposure_min {
            return Err(format!(
                "light.exposure_max ({}) is under light.exposure_min ({})",
                self.exposure_max, self.exposure_min
            ));
        }
        Ok(())
    }
}

/// REAL-LIGHT's numbers in `[light]`.
pub fn real_light() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("light", vec![
        Row::new("light.real_sun", "light units", Range::nonneg(),
            "real light: the sun's light overhead before the air, at the season's unit brightness (the moon's is night_direct of it)"),
        Row::new("light.real_sky", "x sky colour", Range::nonneg(),
            "real light: the sky's soft light, the sky's own colour (as drawn) times this"),
        Row::new("light.real_air.*", "optical depth an air mass", Range::nonneg(),
            "real light: how much of the sun's red, green, blue one air mass takes out (more blue: a low sun is redder and dimmer)"),
        Row::new("light.real_balance", "air masses", Range::nonneg(),
            "real light: air masses the camera's white balance takes out of the sun's colour (1: a sun overhead shows its own colour, only a lower sun reddens)"),
        Row::new("light.real_sky_scatter", "fraction", Range::nonneg(),
            "real light: share of the light the air takes from the sun's beam that lights the shade as sky light (the sky's share rises as the sun sinks)"),
        Row::new("light.winter_tint", "fraction", Range::fraction(),
            "real light, the winter lever: at the tilt season's midwinter, how far the sun's colour moves to deep red and the sky's light to violet and up (0: physics only)"),
        Row::new("light.winter_span_deg", "deg under the mean noon", Range::positive(),
            "real light, the winter lever: how far under the mean noon height (70 deg) the noon sun stands at full midwinter (the year's noon swing)"),
        Row::new("light.winter_sky_gain", "x", Range::nonneg(),
            "real light, the winter lever: how much brighter the sky's light is at full lever and full midwinter (1: twice)"),
        Row::new("light.exposure_key", "linear", Range::positive(),
            "real light: how bright open flat ground is drawn (white, linear) once the exposure has adapted to it"),
        Row::new("light.exposure_adapt", "fraction", Range::fraction(),
            "real light: how far the exposure adapts to the light (1 every hour and season at the key, 0 a fixed exposure)"),
        Row::new("light.exposure_min", "x", Range::positive(),
            "real light: the lowest exposure (how far a bright noon is dimmed)"),
        Row::new("light.exposure_max", "x", Range::positive(),
            "real light: the highest exposure (how far a dark night is lifted)"),
        Row::new("light.exposure_adapt_s", "seconds", Range::nonneg(),
            "real light: seconds the exposure takes to move a factor e toward a new light (0: at once)"),
        Row::new("light.tone_start", "linear", Range::closed(0.0, 0.99),
            "real light: the tone curve keeps colours under this as they are and bends brighter ones toward white without clipping"),
        Row::new("light.tone_desaturate", "fraction", Range::nonneg(),
            "real light: how far a bent bright colour leans toward white"),
    ], Vec::new(), Vec::new()))
}

/// The fine models' detail (FINE-SKIN-APP, Wrysk 2026-10-24): how big a fine voxel is on
/// screen, measured in pixels of a 1080-row frame so animals look the same at any resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FineDetail {
    /// [`FineConfig::normal_px`] at 1080 (4 px: 8 px at 4K).
    #[default]
    Normal,
    /// [`FineConfig::fine_px`] at 1080 (2 px: 4 px at 4K).
    Fine,
}

impl FineDetail {
    pub fn name(self) -> &'static str {
        match self {
            FineDetail::Normal => "normal",
            FineDetail::Fine => "fine",
        }
    }
    pub fn from_name(name: &str) -> Option<FineDetail> {
        match name {
            "normal" => Some(FineDetail::Normal),
            "fine" => Some(FineDetail::Fine),
            _ => None,
        }
    }
}

/// How a rigged fine animal is drawn from its posed skeleton.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FineAnimalDraw {
    /// Bending voxels: the rest model's voxels moved by their bones' blend (FINE-RIG Arm SKIN).
    #[default]
    Skin,
    /// The skinned mesh voxelised every frame (FINE-RIG Arm LIVE).
    Live,
}

impl FineAnimalDraw {
    pub fn name(self) -> &'static str {
        match self {
            FineAnimalDraw::Skin => "skin",
            FineAnimalDraw::Live => "live",
        }
    }
    pub fn from_name(name: &str) -> Option<FineAnimalDraw> {
        match name {
            "skin" => Some(FineAnimalDraw::Skin),
            "live" => Some(FineAnimalDraw::Live),
            _ => None,
        }
    }
}

/// BELLWING-PERCH: **what a landed bellwing looks like** (perched, resting or asleep), options
/// built for the owner to pick from; `folded` is their pick and the default (`hover` is the look before).
/// On a wall each keeps the bell upright at the body's own height, hugging the wall no nearer
/// than the sim holds it; under a roof `folded` and `idle` hang the bell's crown from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BellwingPerch {
    /// The hovering pose held still, standing on the siphon's tip (the bell a siphon's length
    /// above what it is perched on).
    #[default]
    Hover,
    /// The bell settled on what it is perched on, the siphon drawn up into it and the four
    /// vanes folded down along it; it folds as it lands and unfolds as it takes off.
    Folded,
    /// The bell settled the same way, the vanes left spread and drifting slowly.
    Idle,
}

impl BellwingPerch {
    pub const ALL: [BellwingPerch; 3] = [BellwingPerch::Hover, BellwingPerch::Folded, BellwingPerch::Idle];

    pub fn name(self) -> &'static str {
        match self {
            BellwingPerch::Hover => "hover",
            BellwingPerch::Folded => "folded",
            BellwingPerch::Idle => "idle",
        }
    }

    pub fn from_name(name: &str) -> Option<BellwingPerch> {
        BellwingPerch::ALL.into_iter().find(|p| p.name() == name)
    }
}

/// The frame height the detail's pixels are counted at.
pub const FINE_REFERENCE_ROWS: f32 = 1080.0;

/// Opt-in presentation trial; defaults shared with the viewer and registry dump.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FineConfig {
    /// Draw fine model level chains in the free camera.
    pub enabled: bool,
    /// Which of the two sizes below a fine voxel takes on screen.
    pub detail: FineDetail,
    /// `normal` detail: screen pixels a fine voxel covers at its instance's anchor, in a frame
    /// 1080 rows high (scaled with the frame's height: twice this at 4K).
    pub normal_px: f32,
    /// `fine` detail: the same, smaller.
    pub fine_px: f32,
    /// The folder of the fine plant model (`bloomcrown.fvx`), relative to the checkout's root:
    /// a tracked game folder (`assets/fine-models`).
    pub models_dir: std::path::PathBuf,
    /// FINE-PLANTS: the plants drawn on the fine pass, by species name, at every size step,
    /// variant and foliage state (`scripts/blender/bake_fine_models.py --plants`).
    pub plants: Vec<String>,
    /// FINE-PLANTS: the directory of their models, one file a species (`<species>.fvp`, each
    /// model `s<step>-v<variant>-k<state>` in it; `scripts/blender/fine_pack.py`).
    pub plants_dir: std::path::PathBuf,
    /// DRONE-THIRD: the colony AI drone's rig folder (FRIG1, a blank-screen build of
    /// `art/drone/`), relative to the checkout's root as the rigs' are: drawn in the drone
    /// view's third person (`cubarium::voxel::drone`).
    pub drone_dir: std::path::PathBuf,
    /// FINE-PLANTS: model slots the fine pass keeps for plants (each model a plant shows, or a
    /// change it plays, takes one while in use; past them a plant keeps its coarse model).
    pub plant_slots: u32,
    /// FINE-PLANTS: megabytes of built plant models kept in memory for reuse.
    pub plant_cache_mb: u32,
    /// FINE-PLANTS: threads that build plant models off the frame.
    pub plant_build_threads: u32,
    /// FINE-PLANTS-2: megabytes of plant models put on the device a frame (at least one model
    /// a frame; a world's first list and a pass set afresh put every model they need at once).
    pub plant_put_mb: f32,
    /// FINE-PLANTS-2: seconds a world's first plant list may take to build its models on every
    /// core before it is first drawn (so no plant switches from coarse to fine once shown); the
    /// models past it are built off the frame and switch when they land.
    pub plant_first_build_s: f32,
    /// GLOW-HAZE: **a fine plant's glow haze**, by species name: the bloom takes its glow times
    /// this (at least 1, at most about 8.9; a species not listed 1), its faces drawn as before.
    /// The glowcap's fine model glows on a thin rim where its coarse model's corner blocks glow
    /// whole, so its rim takes the strength that throws the coarse model's haze (Wrysk,
    /// 2026-12-08: "Near glowcaps get more glow haze, raised to the far model's").
    pub plant_glow_haze: std::collections::BTreeMap<String, f32>,
    /// SHREDDER-APP: **a fine rig per species**, by lineage name (`frondgrazer`,
    /// `littershredder`: `Founder::name`). A species without an entry (or whose rig fails to
    /// load) keeps its static fine model when it has one, else its coarse figure.
    pub rigs: std::collections::BTreeMap<String, FineRig>,
    /// The old form: the frondgrazer's rig folder alone, read as `rigs.frondgrazer.dir`
    /// (empty: the frondgrazer has no rig). Wins over `rigs.frondgrazer` when both are set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rig_dir: Option<std::path::PathBuf>,
    /// The old form's `rigs.frondgrazer.per_world` (its levels follow: one a halving).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rig_per_world: Option<u32>,
    /// How a rigged animal is drawn from its pose.
    pub animal_draw: FineAnimalDraw,
    /// Seconds a rigged animal's change of clip (rest, walk, graze) cross-fades over.
    pub clip_fade_s: f64,
    /// Body lengths a second of drawn ground speed above which a rigged animal walks.
    pub walk_min_bl_s: f64,
    /// Seconds the drawn ground speed is smoothed over before walking is decided.
    pub speed_smooth_s: f64,
    /// BELLWING-LOOK, for captures: every tinted rig's body drawn as if it carried these
    /// amounts of its two pigments (the bellwing: magenta, amber; each 0..1) in place of its
    /// own. `None` (the app): each body's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pigment_override: Option<[f32; 2]>,
    /// BELLWING-PERCH: what a landed bellwing looks like ([`BellwingPerch`]).
    pub bellwing_perch: BellwingPerch,
    /// Seconds a bellwing takes to fold and settle as it lands, and to unfold before it takes
    /// off (`folded`, `idle`).
    pub bellwing_perch_fold_s: f64,
    /// Seconds one drift of a landed bellwing's spread vanes takes (`idle`).
    pub bellwing_perch_idle_s: f64,
    /// BODY-DRAW: **colonists drawn as their base bodies** (the man's and the woman's, walking
    /// and standing: `rigs.colonist`, [`FineRig::colonist`]) on the fine pass. True (the default
    /// since Wrysk switched them on, 12-08). False: the colonist's figure as before, and its rig
    /// is not loaded.
    pub colonist_bodies: bool,
}
impl Default for FineConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            detail: FineDetail::Normal,
            normal_px: 4.0,
            fine_px: 2.0,
            models_dir: "assets/fine-models".into(),
            plants: ["bloomcrown", "umbrellafrond", "siphonreed", "glowcap", "lanternberry"].map(String::from).to_vec(),
            plants_dir: "assets/voxel-models/fine".into(),
            drone_dir: "assets/fine-rigs/drone".into(),
            plant_slots: 768,
            plant_cache_mb: 768,
            plant_build_threads: 2,
            plant_put_mb: 4.0,
            plant_first_build_s: 10.0,
            // GLOW-HAZE (2026-12-08, `fine_plants_capture candle`, night, bloom 0.3): the ground's
            // luma the lip adds, fine against coarse, was 25.55 / 59.70 bright and 12.10 / 31.58
            // dim at 1; 46.57 / 23.95 at 3.19, 58.32 / 30.90 at 4.875, and at 5 as the log in
            // `art/gen/runs/fine-glow-2026-12-08/candle-after/` (the lip's own luma unchanged).
            plant_glow_haze: std::collections::BTreeMap::from([("glowcap".to_string(), 5.0)]),
            rigs: std::collections::BTreeMap::from([
                ("frondgrazer".to_string(), FineRig::frondgrazer()),
                ("littershredder".to_string(), FineRig::littershredder()),
                ("bellwing".to_string(), FineRig::bellwing()),
                ("chorister".to_string(), FineRig::veilhound()),
                ("skewgaze".to_string(), FineRig::skewgaze()),
                ("colonist".to_string(), FineRig::colonist()),
            ]),
            rig_dir: None,
            rig_per_world: None,
            animal_draw: FineAnimalDraw::Skin,
            clip_fade_s: 0.3,
            walk_min_bl_s: 0.05,
            speed_smooth_s: 0.25,
            pigment_override: None,
            bellwing_perch: BellwingPerch::Folded,
            bellwing_perch_fold_s: 0.35,
            bellwing_perch_idle_s: 4.0,
            colonist_bodies: true,
        }
    }
}

/// SHREDDER-APP: one species' fine rig (`[render.fine.rigs.<lineage>]`): its folder, its
/// chain, where it sits on the coarse figure's anchor, and which clips the sim's states play
/// at what rate.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FineRig {
    /// The rig: a FRIG1 folder (`cubarium_gpu::frig`), relative to the checkout's root (the
    /// shipped rigs are tracked game files under `assets/fine-rigs/`).
    pub dir: std::path::PathBuf,
    /// Fine voxels a world voxel along an edge at the finest level (a power of two).
    pub per_world: u32,
    /// SHREDDER-SIZE: the rig drawn this many times its own size about its origin (its mesh,
    /// its bones' reach, its clips' moves and its walk's ground speed alike), so its fine body
    /// is the size its coarse model draws at every level of detail.
    pub scale: f64,
    /// Levels in the chain, finest first, each half the last (at most one a halving of
    /// `per_world`, down to the world voxel).
    pub levels: u32,
    /// Where the rig's origin sits from the figure's anchor, world voxels along the figure's
    /// forward, up and side axes: the coarse model's middle, so the two overlap where the
    /// level switches.
    pub offset: [f32; 3],
    /// The clip a moving body plays.
    pub walk_clip: String,
    /// The clip an eating body (the sim's `Cropping`) plays.
    pub eat_clip: String,
    /// The clip whose pose at `rest_at_s` a body at rest holds; empty: the rig's rest pose.
    pub rest_clip: String,
    /// The time into `rest_clip` held at rest, seconds.
    pub rest_at_s: f64,
    /// VEILHOUND-FINE: a body at rest plays `rest_clip` looping from its start each bout, in
    /// place of holding its pose at `rest_at_s`. False: held (the look before).
    pub rest_plays: bool,
    /// The walk clip's rate: this times the body's drawn ground speed over the clip's own
    /// (`speed_mps`, a body length a second when the rig gives none); 1 keeps its feet planted.
    pub walk_rate: f64,
    /// Bounds on that rate while walking, in clip-seconds a second (1: the clip as authored).
    pub walk_rate_min: f64,
    pub walk_rate_max: f64,
    /// SIZE-TRUE (Wrysk 2026-11-30: "lets keep the display representative of the actual
    /// simulation"): each level of the chain draws the body's extent rounded to the nearest
    /// whole voxels of that level, so the world-voxel level is the sim's size. False: the ball
    /// rule alone, which rounds each extent up by up to a voxel each end (the look before,
    /// kept for comparisons and a later readjustment).
    pub true_size: bool,
    /// VEILHOUND-FINE: the clip a body moving faster than `run_min_bl_s` plays, at the walk's
    /// rate rule over its own `speed_mps`. Empty: not used (it walks at every speed).
    pub run_clip: String,
    /// Body lengths (the rig's length) a second of drawn ground speed above which a moving
    /// body plays `run_clip`; it walks again below 0.8 of it.
    pub run_min_bl_s: f64,
    /// The clip an asleep body (the sim's `Asleep`) plays, looping. Empty: not used (it rests).
    pub asleep_clip: String,
    /// The clip a still, awake body plays while alert (a strike in progress, kept awake by a
    /// hit, a guard stance, or holding one of `upright_intents`), looping. Empty: not used.
    pub upright_clip: String,
    /// The held intents (names in the lineage's menu, `cubarium_voxel_fauna::intent`) that
    /// read as alert for `upright_clip`. Empty: only the strike, the hit and the guard do.
    pub upright_intents: Vec<String>,
    /// VH-AGES (VEILHOUND-FINE's old rig, Wrysk 2026-12-08: "the mane grows through adulthood
    /// in steps"): the rigs a body draws as it ages, in order, each from a share of its whole
    /// lifespan since birth ([`FineAgeStage`]); `dir` is drawn before the first. Empty: not
    /// used (every body draws `dir`).
    pub age_stages: Vec<FineAgeStage>,
    /// VEILHOUND-CLIPS: the clip a still body plays, looping, while it stands at a meeting's
    /// display (VEILHOUND-DISPLAY: the sim's `MeetPhase::Display`, read from its tactical
    /// memory by `FaunaView::displaying`). Empty: not used.
    pub display_clip: String,
    /// VEILHOUND-CLIPS: the clip a still body plays when it calls one of `howl_calls`,
    /// `howl_loops` loops of it a call, once it stands. Empty: not used.
    pub howl_clip: String,
    /// The call kinds (names in the lineage's list, `cubarium_voxel_fauna::calls::kinds_of`)
    /// that read as calling its pack for `howl_clip`. Empty: none.
    pub howl_calls: Vec<String>,
    /// Loops of `howl_clip` a call plays (at least one).
    pub howl_loops: u32,
    /// VEILHOUND-CLIPS: the one-shot clips into and out of a state's clip ([`FineLead`]).
    /// Empty: every state is entered and left by the cross-fade alone.
    pub leads: Vec<FineLead>,
    /// RS-DRAW: the landing (`cubarium_gpu::fine_pose::PerchClips`): a one-shot clip from the
    /// flying pose to the landed one, played forward over `land_s` as a body comes to rest and
    /// backward before it flies, walks or eats again. Empty: none (the bellwing's landing is
    /// `render.fine.bellwing_perch`'s).
    pub land_clip: String,
    /// Seconds the landing takes, each way.
    pub land_s: f64,
    /// The looped clip a landed body plays, one loop every `landed_s` seconds (its first frame
    /// `land_clip`'s last). Empty: the landing's end is held.
    pub landed_clip: String,
    pub landed_s: f64,
    /// RS-DRAW: a second rig folder (the same bones by name) whose bind is the landed pose: a
    /// landed body draws its mesh, from touchdown until it starts to take off. Relative to the
    /// checkout's root as `dir`. Empty: not used (a landed body draws `dir`'s mesh folded).
    pub perched_dir: std::path::PathBuf,
    /// BODY-DRAW: the lineage's other bodies (rig folders relative to the checkout's root as
    /// `dir`, `dir` the first): the same bones by name and parent, each with its own joints and
    /// so its own clips, played by the entry's clip names. Each body of the lineage is drawn as
    /// one of them, picked by its id (`cubarium::voxel::fine::stand_in`). Empty: every body
    /// draws `dir`.
    pub bodies: Vec<std::path::PathBuf>,
    /// SKEWGAZE-GLIDE (Wrysk 2026-12-11: "add a glide when it coasts or comes down"): the clip
    /// a body in the air plays, looped, while it glides (`cubarium_gpu::fine_pose::PoseClips::
    /// glide`): sinking at `glide_sink_m_s` or more, or level (climbing under
    /// `glide_climb_m_s`) at a drawn ground speed of `glide_min_bl_s` rig lengths a second or
    /// more, a level glide lasting `glide_level_s` and then `glide_burst_s` of beats before it
    /// may glide again (0: never level). Each line is left below 0.8 of it. Empty, or a clip
    /// the rig lacks: not used (it beats in the air the whole time).
    pub glide_clip: String,
    /// Metres a second of drawn sink from which it glides.
    pub glide_sink_m_s: f64,
    /// Metres a second of drawn climb from which it beats.
    pub glide_climb_m_s: f64,
    /// Rig lengths a second of drawn ground speed from which it glides level.
    pub glide_min_bl_s: f64,
    /// Seconds a level glide lasts before a burst of beats (0: it never glides level).
    pub glide_level_s: f64,
    /// Seconds of that burst.
    pub glide_burst_s: f64,
}

/// VH-AGES: one age stage of a species' rig (`[[render.fine.rigs.<lineage>.age_stages]]`): a
/// second rig folder of the same skeleton, drawn from a share of a body's life on.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FineAgeStage {
    /// The rig folder, relative to the checkout's root as the entry's `dir`.
    pub dir: std::path::PathBuf,
    /// The share of its whole drawn lifespan since birth (its age since birth over its age
    /// on arrival plus its drawn lifespan) from which a body draws this stage: at the share it
    /// draws it, a tick before the stage before. Stages are in order of it.
    pub from: f64,
}

impl FineAgeStage {
    pub fn new(dir: &str, from: f64) -> FineAgeStage {
        FineAgeStage { dir: dir.into(), from }
    }
}

/// VEILHOUND-CLIPS: one state clip's lead-in and lead-out (`[[render.fine.rigs.<lineage>.
/// leads]]`): entering the state plays `lead_in` (a one-shot clip from standing to `state`'s
/// first pose) and then `state` from its start; leaving it plays `lead_out` (back to standing)
/// and then the next clip. Two states with the same two leads are one posture: a change
/// between them is a cross-fade.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FineLead {
    pub state: String,
    pub lead_in: String,
    pub lead_out: String,
}

impl FineLead {
    pub fn new(state: &str, lead_in: &str, lead_out: &str) -> FineLead {
        FineLead { state: state.into(), lead_in: lead_in.into(), lead_out: lead_out.into() }
    }
}

impl Default for FineRig {
    fn default() -> Self {
        FineRig {
            dir: std::path::PathBuf::new(),
            per_world: 32,
            scale: 1.0,
            levels: 6,
            offset: [0.0; 3],
            walk_clip: "walk".into(),
            eat_clip: "graze".into(),
            rest_clip: String::new(),
            rest_at_s: 0.0,
            rest_plays: false,
            walk_rate: 1.0,
            walk_rate_min: 0.0,
            walk_rate_max: 1.0e3,
            true_size: true,
            run_clip: String::new(),
            run_min_bl_s: 1.0,
            asleep_clip: String::new(),
            upright_clip: String::new(),
            upright_intents: Vec::new(),
            age_stages: Vec::new(),
            display_clip: String::new(),
            howl_clip: String::new(),
            howl_calls: Vec::new(),
            howl_loops: 1,
            leads: Vec::new(),
            land_clip: String::new(),
            land_s: 0.35,
            landed_clip: String::new(),
            landed_s: 4.0,
            perched_dir: std::path::PathBuf::new(),
            bodies: Vec::new(),
            glide_clip: String::new(),
            glide_sink_m_s: 0.5,
            glide_climb_m_s: 0.5,
            glide_min_bl_s: 4.0,
            glide_level_s: 0.0,
            glide_burst_s: 0.5,
        }
    }
}

impl FineRig {
    /// The frondgrazer's entry (FINE-SKIN-APP's rig, as it drew before entries existed).
    pub fn frondgrazer() -> FineRig {
        FineRig { dir: "assets/fine-rigs/frondgrazer".into(), ..FineRig::default() }
    }

    /// The littershredder's entry (SHREDDER-RIG: walk B and cropping A, Wrysk's pick).
    ///
    /// - **Size** (SIZE-TRUE, Wrysk 2026-11-30: "lets keep the display representative of the
    ///   actual simulation"): drawn at its own size (scale 1), the sim adult's 0.375 m, 3 world
    ///   voxels, at every level of its chain, as its coarse model is (cells x -1.5..1.5 round
    ///   the anchor, `assets/voxel-models/125/littershredder.cvm`). The scale knob stays for a
    ///   later readjustment.
    /// - **Offset**: the rig is centred on the body in x (and z, within 1.3 mm), on the coarse
    ///   model's middle, the anchor. Up 2 mm: its clips plant each claw 1.5 to 3.1 mm into the
    ///   ground (the cropping clip's first frame), so raised, the claws' lowest points stand at
    ///   -1 to 0 mm, within a fine voxel (3.91 mm). Its own rest pose stands on its feeler tips
    ///   with its feet up: at rest it holds the cropping clip's first frame (every foot planted).
    /// - **Finest scale** (FINE-SIZE, Wrysk 2026-12-07: "i dont think littershredder needs to be
    ///   x64.. that seems like a lot of data for a small wormy thing"): 32 fine voxels a world
    ///   voxel (3.91 mm), six levels down to the world voxel; the rig's full mesh is the fine
    ///   model's cells of 2 x 2 x 2 (`org_rig.py`'s `finest`), so no x64 data is stored or loaded.
    /// - **Walk rate**: the walk clip carries the body 0.044 m/s (a 0.5 s cycle) while the sim
    ///   walks it at 0.27 to 0.37 m/s (SHREDDER-APP, 600 s of 48 adults: median 0.32, about 7
    ///   times the clip's): matched, the stub legs would cycle 14 times a second. They step at
    ///   0.28 of the speed ratio instead, held within 0.75 and 2 times the clip's own rate:
    ///   about 4 cycles a second at the sim's walk, the feet sliding rather than blurring.
    pub fn littershredder() -> FineRig {
        FineRig {
            dir: "assets/fine-rigs/littershredder".into(),
            per_world: 32,
            scale: 1.0,
            levels: 6,
            offset: [0.0, 0.016, 0.0],
            walk_clip: "walk".into(),
            eat_clip: "cropping".into(),
            rest_clip: "cropping".into(),
            rest_at_s: 0.0,
            walk_rate: 0.28,
            walk_rate_min: 0.75,
            walk_rate_max: 2.0,
            true_size: true,
            ..FineRig::default()
        }
    }
}

impl FineRig {
    /// The bellwing's entry (BELLWING-LOOK, Wrysk 2026-12-06: "yeah start the bellwing colours
    /// and model"): the picked high-detail model (`art/gen/tools/bellwing_rig.py`, from
    /// `bellwing/build_bellwing.py`), 1.953 mm voxels, seven levels down to the world voxel.
    /// - **Size**: drawn at its own size (scale 1), 10.5 x 23.4 x 23.0 cm hovering; the sim's
    ///   body (12.5 x 12.5 x 6.25 cm) does not change. SIZE-TRUE rounds each level's extent.
    /// - **Offset**: the rig's origin is the bell's axis at its lowest voxel (the siphon's
    ///   tip), set on the figure's anchor as the coarse model's lowest cells are.
    /// - **Clips**: `hover`, its wing beat, while it flies (moving or not) at its own rate (the
    ///   rate held at 1); `feed`, the sipping pose beating, while it eats. Landed it holds the
    ///   rig's rest pose (hovering, still), or what `render.fine.bellwing_perch` names
    ///   (BELLWING-PERCH: the rig's `perch`, `settle` and `idle` clips).
    /// - **Colour**: its folder's `tints.json` (`cubarium_gpu::fine_tint`): each body drawn in
    ///   the row of its own nectar pigment.
    pub fn bellwing() -> FineRig {
        FineRig {
            dir: "assets/fine-rigs/bellwing".into(),
            per_world: 64,
            scale: 1.0,
            levels: 7,
            offset: [0.0, 0.0, 0.0],
            walk_clip: "hover".into(),
            eat_clip: "feed".into(),
            rest_clip: String::new(),
            rest_at_s: 0.0,
            walk_rate: 1.0,
            walk_rate_min: 1.0,
            walk_rate_max: 1.0,
            true_size: true,
            ..FineRig::default()
        }
    }

    /// The skewgaze's jay-size rig, with an authored-rate wingbeat and a held folded pose.
    /// The root mesh is the flying sculpt. Its `perched/` bind reproduces the
    /// separate folded sculpt on the same bones.
    ///
    /// RS-DRAW (the owner's accepted model, drawn as it is): `Founder::Skewgaze`'s entry.
    /// - **Size**: its own (scale 1), about 29 cm long flying, 21 cm folded.
    /// - **Clips**: `hover`, the wing beat, in flight whether it moves or not, at its authored
    ///   rate; `feed` while it eats in the air. Landing (`perch`/`Perched`) plays `perch` over
    ///   its own 0.283 s (18 frames at 60 fps; Wrysk 2026-12-11 picked the quicker motion: a
    ///   0.133 s beat, +/-38 degrees) and holds `idle` (`perch`'s last frame) landed,
    ///   perched or at the nest; taking off plays `perch` backward.
    /// - **Perched mesh**: from touchdown (the landing's end) until it starts to take off it
    ///   draws `perched/`, the folded sculpt with its grasping toes.
    /// - **Glide** (SKEWGAZE-GLIDE, Wrysk 2026-12-11, card 20261210-3tdmy): `glide`, wings held
    ///   out, coming down or cruising level; it beats climbing, hovering or flying slowly. The
    ///   lines from the sim's flight (`cubarium_voxel_fauna`: cruise 12 body lengths a second of
    ///   its 0.25 m body, 3 m/s; vertical pace `lift_speed_fraction` 0.5 of cruise, 1.5 m/s at
    ///   full lift): it glides sinking at 0.3 of the full lift's pace (0.45 m/s) and beats
    ///   climbing at the same; level, it glides from 0.6 of cruise (1.8 m/s, 6.6 lengths a
    ///   second of the 0.273 m rig) for 1.2 s, then beats for 0.6 s (four or five beats of
    ///   0.133 s).
    pub fn skewgaze() -> FineRig {
        FineRig {
            dir: "assets/fine-rigs/skewgaze".into(),
            per_world: 64,
            levels: 7,
            walk_clip: "hover".into(),
            eat_clip: "feed".into(),
            rest_clip: "idle".into(),
            walk_rate_min: 1.0,
            walk_rate_max: 1.0,
            land_clip: "perch".into(),
            land_s: 17.0 / 60.0,
            landed_clip: "idle".into(),
            landed_s: 4.0,
            perched_dir: "assets/fine-rigs/skewgaze/perched".into(),
            glide_clip: "glide".into(),
            glide_sink_m_s: 0.3 * 1.5,
            glide_climb_m_s: 0.3 * 1.5,
            glide_min_bl_s: 6.6,
            glide_level_s: 1.2,
            glide_burst_s: 0.6,
            ..FineRig::default()
        }
    }

    /// The Veilhound's entry (VEILHOUND-FINE, from `art/gen/tools/veilhound_rig.py`: Wrysk
    /// 2026-12-06, "detail 125 mm / 16"): 7.8125 mm voxels, five levels down to the world
    /// voxel; the `old` rig (the same skeleton with mane and beard) for old bodies.
    /// - **Size**: drawn at its own size (scale 1), as the other rigs; SIZE-TRUE rounds each
    ///   level's extent. Its back stands higher than the sim's 0.6 m body: the owner's open
    ///   question, not settled here.
    /// - **Offset**: none: the rig's frame is the coarse model's (+x forward, y up from the
    ///   ground, its origin on the anchor: `assets/voxel-models/125/chorister.cvm`'s cells span
    ///   x -1.375 .. 0.875 m round it, as the rig's body does).
    /// - **Clips** by what it does: asleep `asleep`; eating `graze`; moving `walk`, `run` above
    ///   `run_min_bl_s`; still and alert `upright` ("it can stand upright like a meerkat when
    ///   alert or to look in the distance and while fighting or showing aggression"): a strike,
    ///   a hit's wake, or holding one of the hunt's prey intents; otherwise `rest`, played.
    ///   Every rate keeps its feet planted (1, unbounded).
    /// - **Run**: 0.4 rig lengths a second (0.88 m/s on its 2.2 m), between the walk clip's
    ///   own 0.22 and the run's 0.62: a body plays the clip nearer its pace (the sim's cruise,
    ///   1.4 m/s, is the run's own pace).
    /// - **Old**: from 0.6 of its lifespan, a placeholder ("the mane gets more pronounced
    ///   throughout adulthood, but is maybe absent in adolescence and young adulthood").
    /// - **Leads** (VEILHOUND-CLIPS, Wrysk 2026-12-07: "go ahead and wire stuff in"): it lies
    ///   down into `asleep` and gets up out of it; it rises into `upright` (and `display`, the
    ///   same reared posture) and settles out of it.
    /// - **Howl**: a still hound that calls `regroup_howl` (the sim's call to its pack: at a
    ///   meeting's display, giving a hunt up, at its den hungry, at a kill) howls one loop.
    /// - **Display**: `display` is named but no held intent reads as aggression (the sim's
    ///   own display, a meeting's `MeetPhase::Display`, is in the hound's tactical memory, which
    ///   the presenter's bodies do not carry): it never plays until one does.
    pub fn veilhound() -> FineRig {
        FineRig {
            dir: "assets/fine-rigs/veilhound/young".into(),
            per_world: 16,
            scale: 1.0,
            levels: 5,
            offset: [0.0, 0.0, 0.0],
            walk_clip: "walk".into(),
            eat_clip: "graze".into(),
            rest_clip: "rest".into(),
            rest_at_s: 0.0,
            rest_plays: true,
            walk_rate: 1.0,
            walk_rate_min: 0.0,
            walk_rate_max: 1.0e3,
            true_size: true,
            run_clip: "run".into(),
            run_min_bl_s: 0.4,
            asleep_clip: "asleep".into(),
            upright_clip: "upright".into(),
            upright_intents: ["stalk", "test", "drive", "cut_off", "intercept", "encircle", "harry"].map(String::from).to_vec(),
            // VH-AGES: no mane through adolescence and young adulthood, then a third of the
            // mane, two thirds and the full (old) mane: with a lifespan of 120 world days,
            // about days 48, 60 and 72.
            age_stages: vec![
                FineAgeStage::new("assets/fine-rigs/veilhound/mane-033", 0.40),
                FineAgeStage::new("assets/fine-rigs/veilhound/mane-066", 0.50),
                FineAgeStage::new("assets/fine-rigs/veilhound/old", 0.60),
            ],
            display_clip: "display".into(),
            howl_clip: "howl".into(),
            howl_calls: vec!["regroup_howl".into()],
            howl_loops: 1,
            leads: vec![FineLead::new("asleep", "lie-down", "get-up"), FineLead::new("upright", "rise", "settle"), FineLead::new("display", "rise", "settle")],
            ..FineRig::default()
        }
    }

    /// The colonist's entry (BODY-DRAW, drawn only with [`FineConfig::colonist_bodies`] on):
    /// the two base bodies Wrysk accepted 2026-12-08 (BODY-ART round 4, made and installed by
    /// `art/gen/tools/colonist-body/`), in their undergarments, ending at the neck.
    /// - **Bodies**: the man's (`dir`) and the woman's, one picked for each colonist by its
    ///   id (the colony gives no one a build yet), each in one of its `skin.json`'s tones.
    /// - **Size**: their own (scale 1), 3.906 mm voxels, six levels down to the world voxel;
    ///   standing on the figure's feet (offset none).
    /// - **Clips**: `walk` while it moves, at the sim's ground speed over the clip's own
    ///   1 m/s, so its feet stay planted; still, `rest` (arms down), held. No eating clip.
    pub fn colonist() -> FineRig {
        FineRig {
            dir: "assets/fine-rigs/colonist/man".into(),
            bodies: vec!["assets/fine-rigs/colonist/woman".into()],
            per_world: 32,
            levels: 6,
            walk_clip: "walk".into(),
            eat_clip: String::new(),
            rest_clip: "rest".into(),
            ..FineRig::default()
        }
    }
}

impl FineConfig {
    /// SHREDDER-APP: the rigs in force, by lineage name: `rigs` with the old form's
    /// `rig_dir` / `rig_per_world` read as the frondgrazer's entry (an empty `rig_dir`
    /// removes it), and entries with an empty folder left out.
    pub fn rig_entries(&self) -> std::collections::BTreeMap<String, FineRig> {
        let mut rigs = self.rigs.clone();
        if self.rig_dir.is_some() || self.rig_per_world.is_some() {
            let entry = rigs.entry("frondgrazer".to_string()).or_insert_with(FineRig::frondgrazer);
            if let Some(dir) = &self.rig_dir {
                entry.dir = dir.clone();
            }
            if let Some(per) = self.rig_per_world {
                entry.per_world = per;
                entry.levels = per.max(1).ilog2() + 1;
            }
        }
        rigs.retain(|_, r| !r.dir.as_os_str().is_empty());
        // BODY-DRAW: the colonists' bodies only with their switch on.
        if !self.colonist_bodies {
            rigs.remove("colonist");
        }
        rigs
    }

    /// The detail's pixels at 1080 rows.
    pub fn reference_px(&self) -> f32 {
        match self.detail {
            FineDetail::Normal => self.normal_px,
            FineDetail::Fine => self.fine_px,
        }
    }

    /// Screen pixels a fine voxel covers in a frame `rows` high: the detail's, scaled from
    /// 1080 rows.
    pub fn target_px(&self, rows: u32) -> f32 {
        self.reference_px() * rows.max(1) as f32 / FINE_REFERENCE_ROWS
    }
}

/// The presentation knobs in `[render.fine]`.
pub fn fine_render() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("render", vec![
        Row::new("render.fine.enabled", "bool", Range::fraction(), "draw the fine model trial in the free camera"),
        Row::new("render.fine.detail", "mode (normal, fine)", Range::any(), "which on-screen fine voxel size: normal_px or fine_px"),
        Row::new("render.fine.normal_px", "px at 1080 rows", Range::positive(), "normal detail: fine voxel screen size at each instance anchor, scaled with the frame's height from 1080"),
        Row::new("render.fine.fine_px", "px at 1080 rows", Range::positive(), "fine detail: fine voxel screen size at each instance anchor, scaled with the frame's height from 1080"),
        Row::new("render.fine.plant_slots", "models", Range::at_least(1.0), "fine plants: model slots the fine pass keeps for plants (a plant past them keeps its coarse model)"),
        Row::new("render.fine.plant_cache_mb", "MB", Range::nonneg(), "fine plants: built plant models kept in memory for reuse"),
        Row::new("render.fine.plant_build_threads", "threads", Range::at_least(1.0), "fine plants: threads building plant models off the frame"),
        Row::new("render.fine.plant_put_mb", "MB a frame", Range::nonneg(), "fine plants: plant models put on the device a frame (at least one; a world's first list puts all it needs)"),
        Row::new("render.fine.plant_glow_haze.*", "x glow", Range::at_least(1.0), "fine plants: a species' glow in the bloom's haze is its glow times this (its faces drawn as before; a species not listed 1)"),
        Row::new("render.fine.plant_first_build_s", "s", Range::nonneg(), "fine plants: a world's first plant list builds its models on every core before it is drawn, for at most this long"),
        Row::new("render.fine.rig_per_world", "voxels a world voxel", Range::at_least(1.0), "old form: the frondgrazer rig's finest voxels along a world voxel's edge (rigs.frondgrazer.per_world)"),
        Row::new("render.fine.rigs.*.per_world", "voxels a world voxel", Range::at_least(1.0), "a species' rig: its finest voxels along a world voxel's edge (a power of two)"),
        Row::new("render.fine.rigs.*.scale", "x rig size", Range::positive(), "a species' rig: drawn this many times its own size (mesh, bones, clip moves and walk speed), to match its coarse model"),
        Row::new("render.fine.rigs.*.levels", "levels", Range::at_least(1.0), "a species' rig: levels in its chain, each half the last (at most log2(per_world) + 1)"),
        Row::new("render.fine.rigs.*.offset.*", "world voxels", Range::any(), "a species' rig: its origin from the figure's anchor along forward, up and side (the coarse model's middle)"),
        Row::new("render.fine.rigs.*.rest_at_s", "s", Range::nonneg(), "a species' rig: the time into rest_clip held at rest"),
        Row::new("render.fine.rigs.*.walk_rate", "x speed ratio", Range::positive(), "a species' rig: walk clip rate = this x drawn ground speed / the clip's own speed"),
        Row::new("render.fine.rigs.*.walk_rate_min", "x clip rate", Range::nonneg(), "a species' rig: the walk clip's rate while walking is at least this many times its own"),
        Row::new("render.fine.rigs.*.true_size", "bool", Range::fraction(), "a species' rig: each level of its chain draws the body rounded to the nearest whole voxels (false: rounded up, the look before SIZE-TRUE)"),
        Row::new("render.fine.rigs.*.walk_rate_max", "x clip rate", Range::positive(), "a species' rig: the walk clip's rate while walking is at most this many times its own"),
        Row::new("render.fine.rigs.*.rest_plays", "bool", Range::fraction(), "a species' rig: at rest it plays rest_clip looping (false: holds it at rest_at_s)"),
        Row::new("render.fine.rigs.*.run_min_bl_s", "rig lengths/s", Range::positive(), "a species' rig: drawn ground speed above which a moving body plays run_clip (it walks again below 0.8 of it)"),
        Row::new("render.fine.rigs.*.howl_loops", "loops", Range::at_least(1.0), "a species' rig: loops of howl_clip one call of its pack plays"),
        Row::new("render.fine.rigs.*.age_stages.*.from", "share of lifespan", Range::fraction(), "a species' rig: an age stage's share of a body's whole lifespan since birth from which it draws that stage's rig (stages in order of it)"),
        Row::new("render.fine.rigs.*.land_s", "s", Range::positive(), "a species' rig: its landing clip plays over this as it lands, and backward over it before it takes off"),
        Row::new("render.fine.rigs.*.landed_s", "s", Range::positive(), "a species' rig: one loop of its landed clip"),
        Row::new("render.fine.rigs.*.glide_sink_m_s", "m/s", Range::positive(), "a species' rig: drawn sink from which a body in the air plays glide_clip (it beats again below 0.8 of it)"),
        Row::new("render.fine.rigs.*.glide_climb_m_s", "m/s", Range::positive(), "a species' rig: drawn climb from which a body in the air beats rather than glides (it may glide again below 0.8 of it)"),
        Row::new("render.fine.rigs.*.glide_min_bl_s", "rig lengths/s", Range::positive(), "a species' rig: drawn ground speed from which a body flying level glides (it beats again below 0.8 of it)"),
        Row::new("render.fine.rigs.*.glide_level_s", "s", Range::nonneg(), "a species' rig: a level glide lasts this before a burst of beats (0: it never glides level)"),
        Row::new("render.fine.rigs.*.glide_burst_s", "s", Range::positive(), "a species' rig: the burst of beats that breaks a level glide"),
        Row::new("render.fine.animal_draw", "mode (skin, live)", Range::any(), "how a rigged fine animal is drawn: bending voxels (skin) or the mesh re-voxelised each frame (live)"),
        Row::new("render.fine.clip_fade_s", "s", Range::positive(), "a rigged animal's clip change (rest, walk, graze) cross-fades over this, on the frame clock"),
        Row::new("render.fine.walk_min_bl_s", "body lengths/s", Range::nonneg(), "drawn ground speed above which a rigged animal walks"),
        Row::new("render.fine.speed_smooth_s", "s", Range::positive(), "the drawn ground speed's smoothing time before walking is decided"),
        Row::new("render.fine.bellwing_perch", "mode (hover, folded, idle)", Range::any(), "a landed bellwing: the hovering pose held still (hover), settled with its vanes folded along the bell (folded), or settled with its vanes spread and drifting (idle)"),
        Row::new("render.fine.bellwing_perch_fold_s", "s", Range::positive(), "folded, idle: a bellwing folds and settles over this as it lands, and unfolds over it before it takes off"),
        Row::new("render.fine.bellwing_perch_idle_s", "s", Range::positive(), "idle: one drift of a landed bellwing's spread vanes"),
        Row::new("render.fine.colonist_bodies", "bool", Range::fraction(), "colonists drawn as their base bodies (man, woman), walking and standing, on the fine pass (false: the colonist figure as before)"),
    ], Vec::new(), Vec::new()))
}

#[cfg(test)]
mod fine_detail_tests {
    use super::*;

    #[test]
    fn the_detail_scales_its_1080_pixels_with_the_frame_height() {
        // Hand-picked sizes, not the defaults: a fine voxel of 3 px at 1080 is 4 px at 1440
        // and 6 px at 2160; the other detail's 5 px likewise.
        let normal = FineConfig { detail: FineDetail::Normal, normal_px: 3.0, fine_px: 5.0, ..FineConfig::default() };
        let fine = FineConfig { detail: FineDetail::Fine, ..normal.clone() };
        for (rows, a, b) in [(1080, 3.0, 5.0), (1440, 4.0, 20.0 / 3.0), (2160, 6.0, 10.0)] {
            assert!((normal.target_px(rows) - a).abs() < 1e-5, "{rows}: {}", normal.target_px(rows));
            assert!((fine.target_px(rows) - b).abs() < 1e-5, "{rows}: {}", fine.target_px(rows));
        }
    }

    /// BODY-DRAW: the colonists' bodies are in force only with their switch, which is on by
    /// default (Wrysk 12-08) and set off in the file as `colonist_bodies = false`.
    #[test]
    fn the_colonists_bodies_are_in_force_only_with_their_switch() {
        assert!(FineConfig::default().colonist_bodies);
        let off: FineConfig = from_value(Value::Table("colonist_bodies = false".parse::<toml::Table>().unwrap())).unwrap();
        assert!(!off.rig_entries().contains_key("colonist"));
        let on = FineConfig::default();
        let e = &on.rig_entries()["colonist"];
        assert_eq!((e.dir.as_path(), e.bodies.len()), (std::path::Path::new("assets/fine-rigs/colonist/man"), 1));
    }

    fn rigs_of(text: &str) -> std::collections::BTreeMap<String, FineRig> {
        let cfg: FineConfig = from_value(Value::Table(text.parse::<toml::Table>().unwrap())).unwrap();
        fine_render().check(&std::collections::BTreeMap::from([("fine", cfg.clone())])).unwrap();
        cfg.rig_entries()
    }

    /// SHREDDER-APP: the old single `rig_dir` (and `rig_per_world`) is the frondgrazer's
    /// entry; an empty one takes the frondgrazer's rig away and leaves the others.
    #[test]
    fn the_old_rig_dir_is_read_as_the_frondgrazers_entry() {
        let rigs = rigs_of("rig_dir = \"some/rig\"\nrig_per_world = 16");
        let f = &rigs["frondgrazer"];
        assert_eq!((f.dir.as_path(), f.per_world, f.levels), (std::path::Path::new("some/rig"), 16, 5));
        assert!(rigs.contains_key("littershredder"), "the other entries stay");
        let rigs = rigs_of("rig_dir = \"\"");
        assert!(!rigs.contains_key("frondgrazer") && rigs.contains_key("littershredder"), "{rigs:?}");
        // The old form over a new-form entry: its folder wins, the entry's other knobs stay.
        let rigs = rigs_of("rig_dir = \"old\"\n[rigs.frondgrazer]\ndir = \"new\"\nper_world = 8\nlevels = 2\nwalk_rate = 0.5");
        let f = &rigs["frondgrazer"];
        assert_eq!((f.dir.as_path(), f.per_world, f.levels, f.walk_rate), (std::path::Path::new("old"), 8, 2, 0.5));
    }

    /// The new form: a table per lineage, every knob by name; a table replaces the default
    /// set, so a species without an entry (or with an empty folder) has no rig.
    #[test]
    fn a_rig_per_species_reads_by_name_and_a_missing_entry_has_none() {
        let rigs = rigs_of(
            "[rigs.littershredder]\ndir = \"r\"\nper_world = 8\nscale = 1.5\nlevels = 3\noffset = [-1.5, 0.25, 0.5]\nwalk_clip = \"w\"\neat_clip = \"e\"\nrest_clip = \"e\"\nrest_at_s = 0.2\nwalk_rate = 0.4\nwalk_rate_min = 0.6\nwalk_rate_max = 1.7\n[rigs.capgnawer]\ndir = \"\"",
        );
        assert_eq!(rigs.keys().collect::<Vec<_>>(), ["littershredder"], "no frondgrazer entry; an empty folder is none");
        let r = &rigs["littershredder"];
        assert_eq!(r.scale, 1.5);
        assert_eq!(FineRig::frondgrazer().scale, 1.0, "the frondgrazer draws at its rig's size");
        assert_eq!(
            (r.per_world, r.levels, r.offset, r.walk_clip.as_str(), r.eat_clip.as_str(), r.rest_clip.as_str(), r.rest_at_s, r.walk_rate, r.walk_rate_min, r.walk_rate_max),
            (8, 3, [-1.5, 0.25, 0.5], "w", "e", "e", 0.2, 0.4, 0.6, 1.7)
        );
        let bad: Result<FineConfig, _> = from_value(Value::Table("[rigs.littershredder]\nspeed = 2.0".parse::<toml::Table>().unwrap()));
        assert!(bad.unwrap_err().contains("speed"), "an unknown rig key is refused by name");
        let cfg: FineConfig = from_value(Value::Table("[rigs.littershredder]\nwalk_rate = -1.0".parse::<toml::Table>().unwrap())).unwrap();
        let err = fine_render().check(&std::collections::BTreeMap::from([("fine", cfg)])).unwrap_err();
        assert!(err.contains("render.fine.rigs.littershredder.walk_rate"), "{err}");
    }

    #[test]
    fn the_fine_knobs_read_by_name_and_dump() {
        let doc = "detail = \"fine\"\nanimal_draw = \"live\"".parse::<toml::Table>().unwrap();
        let cfg: FineConfig = from_value(Value::Table(doc)).unwrap();
        assert_eq!((cfg.detail, cfg.animal_draw), (FineDetail::Fine, FineAnimalDraw::Live));
        let wrapped = std::collections::BTreeMap::from([("fine", cfg)]);
        let table = fine_render();
        table.check(&wrapped).unwrap();
        let dump = table.dump(&wrapped).unwrap();
        assert!(dump.iter().any(|d| d.path == "render.fine.detail" && d.value == "\"fine\""), "{:?}", dump.iter().map(|d| (&d.path, &d.value)).collect::<Vec<_>>());
        assert_eq!(FineDetail::from_name(FineDetail::Fine.name()), Some(FineDetail::Fine));
    }

    /// BELLWING-PERCH: every landed look reads by its name and writes back the same; a name
    /// that is none of them is refused; the times must be positive.
    #[test]
    fn the_bellwings_landed_look_round_trips_and_refuses_unknown_names() {
        for perch in BellwingPerch::ALL {
            let doc = format!("bellwing_perch = \"{}\"\nbellwing_perch_fold_s = 0.5\nbellwing_perch_idle_s = 7.0", perch.name()).parse::<toml::Table>().unwrap();
            let cfg: FineConfig = from_value(Value::Table(doc)).unwrap();
            assert_eq!((cfg.bellwing_perch, cfg.bellwing_perch_fold_s, cfg.bellwing_perch_idle_s), (perch, 0.5, 7.0));
            let written = Value::try_from(&cfg).unwrap();
            assert_eq!(written.get("bellwing_perch").and_then(Value::as_str), Some(perch.name()));
            let back: FineConfig = from_value(written).unwrap();
            assert_eq!(back, cfg);
            assert_eq!(BellwingPerch::from_name(perch.name()), Some(perch));
            let wrapped = std::collections::BTreeMap::from([("fine", cfg)]);
            fine_render().check(&wrapped).unwrap();
            let dump = fine_render().dump(&wrapped).unwrap();
            assert!(dump.iter().any(|d| d.path == "render.fine.bellwing_perch" && d.value == format!("\"{}\"", perch.name())));
        }
        for bad in ["bellwing_perch = \"asleep\"", "bellwing_perch = \"Folded\"", "bellwing_perch = 1"] {
            let got: Result<FineConfig, _> = from_value(Value::Table(bad.parse::<toml::Table>().unwrap()));
            assert!(got.is_err(), "{bad} was read as {:?}", got.map(|c| c.bellwing_perch));
        }
        assert_eq!(BellwingPerch::from_name("asleep"), None);
        for bad in ["bellwing_perch_fold_s = 0.0", "bellwing_perch_idle_s = -1.0"] {
            let cfg: FineConfig = from_value(Value::Table(bad.parse::<toml::Table>().unwrap())).unwrap();
            let err = fine_render().check(&std::collections::BTreeMap::from([("fine", cfg)])).unwrap_err();
            assert!(err.contains(bad.split(' ').next().unwrap()), "{err}");
        }
    }
}

/// Pitch-aware free-camera limits, shared by the app and parameter dump.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TorusZoomConfig {
    /// Pitch in degrees through which the original maximum reach is kept.
    pub torus_zoom_low_pitch_deg: f32,
    /// Pitch in degrees at which the ground-frame limit is fully applied.
    pub torus_zoom_steep_pitch_deg: f32,
    /// Fraction of the haze-start radius available to the frame's ground corners.
    pub torus_zoom_haze_fraction: f32,
}

impl Default for TorusZoomConfig {
    fn default() -> Self {
        Self {
            torus_zoom_low_pitch_deg: 35.0,
            torus_zoom_steep_pitch_deg: 75.0,
            torus_zoom_haze_fraction: 0.9,
        }
    }
}

/// `[light]` free-camera controls; the renderer is unchanged for rings.
pub fn torus_zoom() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("light", vec![
        Row::new("light.torus_zoom_low_pitch_deg", "degrees", Range::closed(5.0, 90.0).open_hi(),
            "torus: keep original maximum zoom through this pitch"),
        Row::new("light.torus_zoom_steep_pitch_deg", "degrees", Range::closed(5.0, 90.0),
            "torus: fully apply the ground-corner zoom cap at this pitch; greater than low pitch"),
        Row::new("light.torus_zoom_haze_fraction", "fraction", Range { lo: 0.0, hi: 1.0, lo_open: true, hi_open: false },
            "torus: fraction of haze-start radius available to steep-view ground corners"),
    ], Vec::new(), Vec::new()))
}

/// The free camera's antialiasing (AA-SETTINGS): how edges are smoothed. The render scale
/// (`light.taa_render_ratio`) is its own setting and applies under every choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Antialiasing {
    /// One sample a pixel, no jitter, no blending over frames.
    Off,
    /// One jittered sample a pixel, blended over frames (the temporal resolve).
    #[default]
    Smooth,
    /// Four samples a pixel (MSAA).
    FourSamples,
}

impl Antialiasing {
    pub fn name(self) -> &'static str {
        match self { Self::Off => "off", Self::Smooth => "smooth", Self::FourSamples => "four_samples" }
    }
}

/// FSR-PORT (Wrysk, 2026-12-13, card 20261213-re2ej: trial AMD's FSR upscaler behind a switch
/// left off): what resolves Smooth's jittered frames. Not in the settings menu.
/// FSR-ON (Wrysk, 2026-12-13, from the films side by side): FSR becomes Smooth, with the
/// game's own resolve where FSR cannot run on the device (the render core's fallback).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmoothResolve {
    /// The game's own temporal resolve (TAA-2).
    Own,
    /// AMD's FSR 3.1 upscaler.
    #[default]
    Fsr,
}

impl SmoothResolve {
    pub fn name(self) -> &'static str {
        match self { Self::Own => "own", Self::Fsr => "fsr" }
    }
}

/// PLANT-MV: what FSR's motion vectors hold when Smooth resolves through FSR: the camera's
/// motion alone (the trial's, with the reactive mask over plants), or the swaying plants' own
/// too (a velocity target they write; their pixels then lose the mask). Not in the settings
/// menu; for comparing the two.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FsrMotion {
    /// Camera motion rebuilt from depth (the trial as it was).
    Camera,
    /// The plants' own motion where they write it, camera motion elsewhere.
    #[default]
    Objects,
}

impl FsrMotion {
    pub fn name(self) -> &'static str {
        match self { Self::Camera => "camera", Self::Objects => "objects" }
    }
}

impl std::str::FromStr for FsrMotion {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "camera" => Ok(Self::Camera),
            "objects" => Ok(Self::Objects),
            _ => Err(format!("fsr_motion must be camera or objects, got {value:?}")),
        }
    }
}

/// FEED-STEP (`[light] life_step`): which clock a changing plant record's look (its cells'
/// growth, fades, colours and glow) follows in the GPU world. A trial, not in the settings
/// menu; the default is today's look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifeStep {
    /// Every picture's clock (today's).
    #[default]
    Picture,
    /// The picture's clock held from the first picture that shows each new world tick, so a
    /// picture between two ticks redoes none of the plants' light.
    Tick,
}

impl LifeStep {
    pub fn name(self) -> &'static str {
        match self { Self::Picture => "picture", Self::Tick => "tick" }
    }
}

impl std::str::FromStr for LifeStep {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "picture" => Ok(Self::Picture),
            "tick" => Ok(Self::Tick),
            _ => Err(format!("life_step must be picture or tick, got {value:?}")),
        }
    }
}

impl std::str::FromStr for SmoothResolve {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "own" => Ok(Self::Own),
            "fsr" => Ok(Self::Fsr),
            _ => Err(format!("smooth_resolve must be own or fsr, got {value:?}")),
        }
    }
}

impl std::str::FromStr for Antialiasing {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "off" => Ok(Self::Off),
            "smooth" => Ok(Self::Smooth),
            "four_samples" => Ok(Self::FourSamples),
            _ => Err(format!("antialiasing must be off, smooth or four_samples, got {value:?}")),
        }
    }
}

/// The viewer's direct-sun setting, independent of world state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SunShadows {
    #[default]
    Map,
    Traced,
}

impl SunShadows {
    pub fn name(self) -> &'static str {
        match self { Self::Map => "map", Self::Traced => "traced" }
    }
}

impl std::str::FromStr for SunShadows {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "map" => Ok(Self::Map),
            "traced" => Ok(Self::Traced),
            _ => Err(format!("sun shadows must be map or traced, got {value:?}")),
        }
    }
}

/// FAR-LOOKS (`[light] fine_sun`): how fine models (ground cover, animals) ask whether the sun
/// reaches a fragment when traced shadows are on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FineSun {
    /// The software march (`rcSun`), the only path before FAR-LOOKS.
    March,
    /// Trace the terrain with the hardware ray query, the way the terrain and plant passes do.
    /// The default since FAR-LOOKS: the same picture as the march (a still at midday differs in
    /// 76 of 3.7 M pixels by at most 16 of 255) at less card time.
    #[default]
    Hardware,
}

impl FineSun {
    pub fn name(self) -> &'static str {
        match self { Self::March => "march", Self::Hardware => "hardware" }
    }
}

impl std::str::FromStr for FineSun {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "march" => Ok(Self::March),
            "hardware" => Ok(Self::Hardware),
            _ => Err(format!("fine sun must be march or hardware, got {value:?}")),
        }
    }
}

/// Free-camera shading controls stored under `[light]` in the desktop config.
///
/// The one-light budget uses the actual target pixel. Other budgets and the plant cap
/// scale from 1080p reference pixels.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShadeCapConfig {
    /// Terrain cap threshold. One light uses target pixels, other budgets use 1080p pixels.
    pub shade_cap_under_px: f32,
    /// Terrain light budget. One shares a light across subpixel samples, three restores the legacy cap, zero disables capping.
    pub shade_cap_texels: u32,
    /// One light: the texel size in target pixels at and under which a terrain pixel takes one
    /// light; from it up to one pixel the exact rule and the one light blend.
    pub one_light_full_px: f32,
    /// One light: which texel's light a pixel under one light takes ([`OneLightAnchor`]).
    pub one_light_anchor: OneLightAnchor,
    /// Plant face-texel span in 1080p pixels under which a plant cell shades as one box (`0` off).
    pub shade_cap_plants_under_px: f32,
    /// Share a top-centre direct-sun sample across each posed animal body cube.
    pub figure_sun_per_cube: bool,
    /// FAR-LOOKS: how fine models and animals query direct sun under traced shadows (`march` or `hardware`).
    pub fine_sun: FineSun,
    /// Draw sub-voxel latticevine in the free camera.
    pub vine_fine: bool,
    /// Maximum submitted vine quads per frame, including visible copies and fades.
    pub vine_fine_quads: u32,
    /// Maximum resident bytes of packed vine faces, shared across copies.
    pub vine_fine_bytes: u32,
    /// Maximum background vine bakers (1–8, up to half the available CPUs).
    pub vine_fine_workers: u32,
    pub sun_shadows: SunShadows,
    pub antialiasing: Antialiasing,
    /// FSR-PORT: what resolves Smooth's frames (FSR by default, FSR-ON).
    pub smooth_resolve: SmoothResolve,
    /// FSR-PORT: FSR's RCAS sharpening, 0..=1 (0 bypasses it, the trial's value).
    pub fsr_sharpness: f32,
    /// FSR-ON: the reactive mask's value, 0..=1, on surfaces that may move with no motion
    /// vector (figures, water, plants without one) while the life clock runs.
    pub fsr_reactive: f32,
    /// PLANT-MV: what FSR's motion vectors hold (the plants' own by default).
    pub fsr_motion: FsrMotion,
    /// FEED-STEP: the clock a changing plant's look follows in the GPU world.
    pub life_step: LifeStep,
    pub shadow_growth_steps: u32,
    pub shadow_index_pages_per_frame: u32,
    pub shadow_tile_texels: u32,
    pub shadow_tiles_per_frame: u32,
    pub shadow_drift_texels: f32,
    pub shadow_ground_mask: u32,
    /// The render scale: output to scene dimension ratio under every antialiasing choice.
    pub taa_render_ratio: f32,
    pub taa_period: u32,
    pub taa_still_frames: f32,
    pub taa_move_frames: f32,
    pub taa_live_frames: f32,
    pub taa_depth_tolerance: f32,
    pub taa_change: f32,
    pub taa_zoom_limit: f32,
    pub taa_history_filter: f32,
    pub taa_cut_distance: f32,
    pub taa_cut_angle: f32,
    /// IMAGE-AA: a single-frame edge filter over the displayed picture: 0 off, 1 FXAA,
    /// 2 SMAA (luma edges), 3 SMAA (surface edges).
    pub image_aa: u32,
    /// A dirty cached plant tile keeps its last depths until it is repainted (false: cleared at once).
    pub shadow_hold_tiles: bool,
    /// SUNMAP-STALE: swap a replacement sun projection in once every visible tile has been painted
    /// for it (false: once it owes nothing).
    pub shadow_swap_painted: bool,

}

/// ONE-LIGHT-4 (`[light] one_light_anchor`): where a terrain pixel under one light takes that
/// light. Which one ships is the owner's look call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OneLightAnchor {
    /// The central texel of the pixel's most-covered sun-facing face: one light a face.
    #[default]
    Face,
    /// The texel under the pixel's centre on that face: one light a texel.
    Texel,
}

impl Default for ShadeCapConfig {
    fn default() -> Self {
        Self {
            shade_cap_under_px: 1.0,
            shade_cap_texels: 1,
            one_light_full_px: 0.8,
            one_light_anchor: OneLightAnchor::Face,
            shade_cap_plants_under_px: 0.0,
            figure_sun_per_cube: false,
            fine_sun: FineSun::Hardware,
            vine_fine: true,
            vine_fine_quads: 500_000,
            vine_fine_bytes: 8 * 1024 * 1024,
            vine_fine_workers: 4,
            sun_shadows: SunShadows::default(),
            antialiasing: Antialiasing::default(),
            smooth_resolve: SmoothResolve::Fsr,
            fsr_sharpness: 0.0,
            fsr_reactive: 0.5,
            fsr_motion: FsrMotion::Objects,
            life_step: LifeStep::Picture,
            shadow_growth_steps: 4,
            shadow_index_pages_per_frame: 512,
            shadow_tile_texels: 128,
            shadow_tiles_per_frame: 8,
            shadow_drift_texels: 4.0,
            shadow_ground_mask: 20,
            taa_render_ratio: 1.0,
            taa_period: 8,
            taa_still_frames: 64.0,
            taa_move_frames: 8.0,
            taa_live_frames: 4.0,
            taa_depth_tolerance: 0.02,
            taa_change: 0.03,
            taa_zoom_limit: 1.5,
            taa_history_filter: 1.0,
            taa_cut_distance: 16.0,
            taa_cut_angle: 20.0,
            image_aa: 0,
            shadow_hold_tiles: true,
            shadow_swap_painted: true,
        }
    }
}

/// `[light]` free-camera shading controls.
pub fn shade_cap() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("light", vec![
        Row::new("light.shade_cap_texels", "texels", Range::nonneg(),
            "terrain light budget: 1 shares one light below a target pixel, 3 restores the previous class-aware cap, 0 shades every texel"),
        Row::new("light.one_light_full_px", "px", Range::fraction(),
            "one light: the texel size in target pixels at and under which a terrain pixel takes one light; from it up to 1 px the two rules blend (needs shade_cap_texels = 1)"),
        Row::new("light.one_light_anchor", "mode (face, texel)", Range::any(),
            "one light: the texel whose light a pixel takes on its most-covered sun-facing face: its central texel (face) or the texel under the pixel's centre (texel)"),
        Row::new("light.shade_cap_under_px", "px", Range::nonneg(),
            "terrain cap threshold (0 off): one light uses target pixels up to 1 px; other budgets scale this from 1080p"),
        Row::new("light.shade_cap_plants_under_px", "1080p px", Range::nonneg(),
            "free camera: plant face-texel span at 1080p under which a plant cell shades as one box (scaled by render height / 1080; 0 off)"),
        Row::new("light.vine_fine", "bool", Range::fraction(),
            "Draw sub-voxel latticevine in the free camera."),
        Row::new("light.vine_fine_quads", "quads", Range::nonneg(),
            "Maximum submitted vine quads per frame, including visible copies and fades."),
        Row::new("light.vine_fine_workers", "threads", Range::nonneg(),
            "Maximum background vine bakers (1–8, up to half the available CPUs)."),
        Row::new("light.vine_fine_bytes", "bytes", Range::nonneg(),
            "Maximum resident bytes of packed vine faces, shared across copies."),
        Row::new("light.antialiasing", "mode (smooth, four_samples)", Range::any(),
            "free camera: temporal resolve at the selected render scale or four samples at full size"),
        Row::new("light.smooth_resolve", "mode (own, fsr)", Range::any(),
            "free camera, Smooth: AMD's FSR 3.1 upscaler (the game's own temporal resolve where FSR cannot run), or the game's own (not in the settings menu)"),
        Row::new("light.fsr_sharpness", "fraction", Range::fraction(),
            "free camera, Smooth through FSR: RCAS sharpening (0 bypasses it)"),
        Row::new("light.fsr_reactive", "fraction", Range::fraction(),
            "free camera, Smooth through FSR: the reactive mask on figures, water and plants without motion vectors while life moves (1 trusts this frame alone)"),
        Row::new("light.fsr_motion", "mode (camera, objects)", Range::any(),
            "free camera, Smooth through FSR: motion vectors from the camera alone, or the swaying plants' own too (a trial; not in the settings menu)"),
        Row::new("light.life_step", "mode (picture, tick)", Range::any(),
            "GPU world: a changing plant's growth, fades, colours and glow follow every picture's clock, or the clock of the picture that first showed the newest world tick (pictures between ticks redo none of the plants' light; a trial, not in the settings menu)"),
        Row::new("light.sun_shadows", "mode (map, traced)", Range::any(),
            "direct sun: filtered cached shadow map or traced shadows (software march without ray queries)"),
        Row::new("light.shadow_growth_steps", "steps", Range::nonneg(),
            "samples of a cell grow interval for cached fractional coverage (minimum one)"),
        Row::new("light.shadow_index_pages_per_frame", "pages", Range::nonneg(),
            "maximum source pages indexed per frame for a new sun projection (minimum one)"),
        Row::new("light.shadow_tile_texels", "texels", Range::nonneg(),
            "cached depth tile width, rounded up to a power of two between 16 and half the map"),
        Row::new("light.shadow_tiles_per_frame", "tiles", Range::nonneg(),
            "per-frame repaint budget for cached plant depths. A returning held tile repaints before it is sampled"),
        Row::new("light.shadow_drift_texels", "map texels", Range::nonneg(),
            "maximum projected displacement at world height before starting the next plant map"),
        Row::new("light.shadow_ground_mask", "species bits", Range::nonneg(),
            "species omitted from cached sun casters (springturf and velvetpad by default)"),
        Row::new("light.taa_render_ratio", "ratio", Range::closed(1., 2.),
            "Output pixels per scene pixel along each axis, under every antialiasing choice (1 native)"),
        Row::new("light.taa_period", "frames", Range::nonneg(),
            "Length of the repeating Halton(2,3) jitter cycle (minimum one)"),
        Row::new("light.taa_still_frames", "frames", Range::nonneg(),
            "History length on an unchanged camera once a jitter cycle is in"),
        Row::new("light.taa_move_frames", "frames", Range::nonneg(),
            "Longest history while the camera moves").retired(&[2.0]),
        Row::new("light.taa_live_frames", "frames", Range::nonneg(),
            "Longest history of plant and water pixels while the life clock runs"),
        Row::new("light.taa_depth_tolerance", "fraction", Range::fraction(),
            "Relative view-depth slack of the history depth test"),
        Row::new("light.taa_change", "fraction", Range::fraction(),
            "Stationary restart tolerance as a fraction of the current sample's square-root luma"),
        Row::new("light.taa_zoom_limit", "ratio", Range::nonneg(),
            "History tap magnification (old footprint over new) past which it is dropped"),
        Row::new("light.taa_history_filter", "mode", Range::fraction(),
            "Moving camera: history between texels, 0 bilinear or 1 Catmull-Rom kept inside its four texels"),
        Row::new("light.taa_cut_distance", "voxels", Range::nonneg(),
            "Eye translation in one frame that discards history"),
        Row::new("light.taa_cut_angle", "degrees", Range::nonneg(),
            "View rotation in one frame that discards history"),
        Row::new("light.image_aa", "mode", Range::closed(0., 3.),
            "Development single-frame antialiasing of the displayed picture: 0 off, 1 FXAA, 2 SMAA (luma edges), 3 SMAA (surface edges)"),
        Row::new("light.shadow_hold_tiles", "bool", Range::fraction(),
            "true keeps a dirty cached plant tile's last depths until repaint. False clears the tile at once and leaves a hole until repaint"),
        Row::new("light.shadow_swap_painted", "bool", Range::fraction(),
            "true swaps a replacement sun projection in once every visible tile is painted for it. False waits until it owes nothing, which growing plants can postpone for good"),
        Row::new("light.figure_sun_per_cube", "bool", Range::fraction(),
            "free camera: share one direct-sun sample across each animal body cube"),
        Row::new("light.fine_sun", "mode (march, hardware)", Range::any(),
            "free camera: how fine models and animals test direct sun under traced shadows (march: software march, hardware: terrain hardware ray query)"),
    ], Vec::new(), Vec::new()))
}

#[cfg(test)]
mod torus_haze_tests {
    use super::*;

    #[test]
    fn torus_haze_knobs_round_trip_and_dump_including_off() {
        let cfg = TorusHazeConfig { torus_haze_start_worlds: 0.8, torus_haze_ramp_worlds: 0.4, torus_haze_curve: 1.0, torus_haze_enabled: false };
        let value = to_value(&cfg).unwrap();
        let copy: TorusHazeConfig = from_value(value).unwrap();
        assert_eq!(copy.torus_haze_start_worlds, cfg.torus_haze_start_worlds);
        assert_eq!(copy.torus_haze_ramp_worlds, cfg.torus_haze_ramp_worlds);
        assert_eq!(copy.torus_haze_curve, cfg.torus_haze_curve);
        assert!(!copy.torus_haze_enabled);
        let table = torus_haze();
        table.check(&copy).unwrap();
        let dump = table.dump(&copy).unwrap();
        assert_eq!(dump.len(), 4);
        assert!(dump.iter().any(|d| d.path == "light.torus_haze_enabled" && d.value == "false"));
        assert!(table.check(&TorusHazeConfig { torus_haze_ramp_worlds: 0.0, ..copy }).is_err());
        for curve in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(table.check(&TorusHazeConfig { torus_haze_curve: curve, ..copy }).is_err());
        }
    }
}

#[cfg(test)]
mod torus_zoom_tests {
    use super::*;

    #[test]
    fn torus_zoom_knobs_round_trip_and_validate_ranges() {
        let cfg = TorusZoomConfig {
            torus_zoom_low_pitch_deg: 24.0,
            torus_zoom_steep_pitch_deg: 82.0,
            torus_zoom_haze_fraction: 0.8,
        };
        let value = to_value(&cfg).unwrap();
        let copy: TorusZoomConfig = from_value(value).unwrap();
        assert_eq!(copy.torus_zoom_low_pitch_deg, cfg.torus_zoom_low_pitch_deg);
        assert_eq!(copy.torus_zoom_steep_pitch_deg, cfg.torus_zoom_steep_pitch_deg);
        assert_eq!(copy.torus_zoom_haze_fraction, cfg.torus_zoom_haze_fraction);
        let table = torus_zoom();
        table.check(&copy).unwrap();
        assert_eq!(table.dump(&copy).unwrap().len(), 3);
        for fraction in [0.0, -0.1, 1.1, f32::NAN] {
            assert!(table.check(&TorusZoomConfig { torus_zoom_haze_fraction: fraction, ..copy }).is_err());
        }
    }
}

#[cfg(test)]
mod shade_cap_tests {
    use super::*;

    #[test]
    fn shade_cap_knobs_round_trip_and_validate_ranges() {
        let cfg = ShadeCapConfig {
            shade_cap_under_px: 1.0,
            shade_cap_plants_under_px: 0.5,
            shade_cap_texels: 3,
            one_light_full_px: 0.75,
            one_light_anchor: OneLightAnchor::Texel,
            figure_sun_per_cube: true,
            fine_sun: FineSun::Hardware,
            sun_shadows: SunShadows::Traced,
            shadow_growth_steps: 7,
            shadow_index_pages_per_frame: 72,
            shadow_tile_texels: 64,
            shadow_tiles_per_frame: 5,
            shadow_drift_texels: 2.5,
            shadow_ground_mask: 4,
            shadow_hold_tiles: false,
            ..Default::default()
        };
        let value = to_value(&cfg).unwrap();
        let copy: ShadeCapConfig = from_value(value).unwrap();
        assert_eq!(copy.shade_cap_under_px, cfg.shade_cap_under_px);
        assert_eq!(copy.shade_cap_plants_under_px, cfg.shade_cap_plants_under_px);
        assert!(copy.figure_sun_per_cube);
        let table = shade_cap();
        table.check(&copy).unwrap();
        let dump = table.dump(&copy).unwrap();
        // The shade cap's knobs, the shadow map's, the sun choice, the antialiasing choice, the
        // fine latticevine's four, the fine-pass sun mode, the Smooth resolve's two (FSR-PORT),
        // FSR's motion (PLANT-MV), its reactive mask (FSR-ON) and the life clock's step
        // (FEED-STEP).
        assert_eq!(dump.len(), 14 + 12 + 1 + 1 + 4 + 1 + 2 + 1 + 1 + 1);
        assert!(dump.iter().any(|d| d.path == "light.life_step" && d.value == "\"picture\""));
        assert!(dump.iter().any(|d| d.path == "light.shadow_hold_tiles" && d.value == "false"));
        assert!(dump.iter().any(|d| d.path == "light.sun_shadows" && d.value == "\"traced\""));
        assert!(dump.iter().any(|d| d.path == "light.fine_sun" && d.value == "\"hardware\""));
        let defaults: ShadeCapConfig = from_value(to_value(&toml::Table::new()).unwrap()).unwrap();
        table.check(&defaults).unwrap();
        assert!(defaults.shadow_hold_tiles);
        assert_eq!(defaults.sun_shadows, SunShadows::Map);
        assert_eq!(defaults.fine_sun, FineSun::Hardware);
        assert!(toml::from_str::<ShadeCapConfig>("sun_shadows = \"other\"").is_err());
        assert!(toml::from_str::<ShadeCapConfig>("fine_sun = \"other\"").is_err());
        assert_eq!("march".parse::<FineSun>().unwrap(), FineSun::March);
        assert_eq!("hardware".parse::<FineSun>().unwrap(), FineSun::Hardware);
        assert!("bogus".parse::<FineSun>().is_err());
        for (key,value) in [("shadow_growth_steps","7"),("shadow_index_pages_per_frame","72"),
            ("shadow_tile_texels","64"),("shadow_tiles_per_frame","5"),("shadow_drift_texels","2.5"),
            ("shadow_ground_mask","4")] {
            assert!(dump.iter().any(|d| d.path == format!("light.{key}") && d.value == value));
        }
        assert!(dump.iter().any(|d| d.path == "light.one_light_anchor" && d.value == "\"texel\""), "{dump:?}");
        assert!(dump.iter().any(|d| d.path == "light.one_light_full_px" && d.value == "0.75"));
        assert!(dump.iter().any(|d| d.path == "light.shade_cap_texels" && d.value == "3"));
        assert!(dump.iter().any(|d| d.path == "light.figure_sun_per_cube" && d.value == "true"));
        assert!(dump.iter().any(|d| d.path == "light.shade_cap_under_px" && d.value == "1.0"));
        assert!(dump.iter().any(|d| d.path == "light.shade_cap_plants_under_px" && d.value == "0.5"));
        for bad in [-0.1, f32::NAN, f32::INFINITY] {
            assert!(table.check(&ShadeCapConfig { shade_cap_under_px: bad, ..copy }).is_err());
            assert!(table.check(&ShadeCapConfig { shade_cap_plants_under_px: bad, ..copy }).is_err());
            assert!(table.check(&ShadeCapConfig { one_light_full_px: bad, ..copy }).is_err());
        }
    }

    #[test]
    fn meadow_wind_cover_far_px_round_trips_and_validates() {
        // The default itself is a tuned look, not pinned here.
        let defaults: MeadowWindConfig = from_value(to_value(&toml::Table::new()).unwrap()).unwrap();
        let cfg = MeadowWindConfig { cover_far_px: 4.5, ..defaults };
        let copy: MeadowWindConfig = from_value(to_value(&cfg).unwrap()).unwrap();
        assert_eq!(copy.cover_far_px, 4.5);
        let wrapped = std::collections::BTreeMap::from([("meadow", copy)]);
        meadow_wind().check(&wrapped).unwrap();
        for bad in [-0.5, f32::NAN, f32::INFINITY] {
            let w = std::collections::BTreeMap::from([("meadow", MeadowWindConfig { cover_far_px: bad, ..copy })]);
            assert!(meadow_wind().check(&w).is_err());
        }
    }
}

#[cfg(test)]
mod assets_home_tests {
    use super::*;

    /// ASSETS-HOME (Wrysk 2026-12-07: "make a rule that game is not allowed to import anything
    /// from art/"): every folder the fine pass reads by default is a game folder under
    /// `assets/`, never one with an `art` component. The full walk (every shipped config, the
    /// folders loading) is `cubarium::voxel::assets_home_tests`.
    #[test]
    fn the_fine_defaults_read_from_assets_never_from_art() {
        let c = FineConfig::default();
        let mut paths = vec![("render.fine.models_dir".to_string(), c.models_dir.clone())];
        for (name, r) in c.rig_entries() {
            paths.push((format!("render.fine.rigs.{name}.dir"), r.dir.clone()));
            for (k, st) in r.age_stages.iter().enumerate() {
                paths.push((format!("render.fine.rigs.{name}.age_stages.{k}.dir"), st.dir.clone()));
            }
            if !r.perched_dir.as_os_str().is_empty() {
                paths.push((format!("render.fine.rigs.{name}.perched_dir"), r.perched_dir.clone()));
            }
        }
        assert!(paths.len() >= 2, "the defaults name a model folder and at least one rig");
        for (key, p) in paths {
            assert!(!p.components().any(|c| c.as_os_str() == "art"), "{key} {} reads from art/", p.display());
            assert!(p.starts_with("assets"), "{key} {} is not a game folder under assets/", p.display());
        }
    }
}

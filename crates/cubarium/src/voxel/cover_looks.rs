//! **Ground-cover look candidates** (LOOK-GRASS, plan `/build/scratch/GRASS-PLAN/plan.md` §3):
//! each candidate is a pure rule per covered face, `(inputs, neighbours, level) -> cells`,
//! drawn by the specimen `examples/cover_look_capture.rs` through the render core's fine
//! pass. **Prototype only**: no app path, default or save reads this module, and no look
//! here is chosen. Every look call is Wrysk's.
//!
//! # The frame (plan §3.2)
//!
//! - [`FaceIn`]: one covered support face, as the field stores it (cover, fill, size,
//!   cured, moisture, defence, stripped, parcel) and the species' colours. Until the
//!   field runs, the specimen fills it from a ground-cover stand on its own face (cover 1),
//!   the mapping the conversion will use.
//! - [`Neighbours`]: the same species' cover and the support's rise in the eight columns
//!   around, for edges.
//! - [`Level`]: [`Level::Near`] answers in eighths of a voxel; the fine pass derives the
//!   quarter and half levels from it by its ball downsample (the vine's levels,
//!   `vine_fine::levels`). [`Level::Mid`] answers in world voxels: the plain mark drawn
//!   mid and far.
//! - [`Env`]: what the renderer adds: the clock, the wind, and the stand cells the control
//!   copies.
//! - [`Cell`]: a cell in the level's units, from the low corner of the air cell over the
//!   face (`x`, `z` in `0..scale` stay on the face; `y` 0 is the cell resting on it), and
//!   its sRGB colour.
//!
//! # Registering a candidate
//!
//! A candidate is a `&'static dyn CoverLook`, listed in one table: grass in [`GRASS`] here,
//! moss in `cover_looks_moss.rs`'s `LOOKS` (LOOK-MOSS's own file). [`all`] is every table;
//! the specimen picks candidates by [`CoverLook::name`].

use cubarium_voxel_flora::{Site, Species};
use rustc_hash::FxHashMap;

/// LOOK-MOSS's candidates: its own file, registered in [`all`].
#[path = "cover_looks_moss.rs"]
pub mod moss;
#[path = "cover_looks_astra.rs"]
pub mod astra;
#[path = "cover_looks_sward.rs"]
mod sward;
#[path = "cover_looks_meadow.rs"]
pub mod meadow;

#[path = "cover_patch_field.rs"]
pub mod patch_field;

/// Eighths per voxel at [`Level::Near`].
pub const NEAR: i32 = 8;

/// Which drawing a rule is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    /// Sub-voxel cells, eighths of a voxel (the 1/4 and 1/2 levels are derived from it).
    Near,
    /// World voxels: the plain mark mid and far.
    Mid,
}

impl Level {
    /// The level's cells per world voxel along an edge.
    pub fn scale(self) -> i32 {
        match self {
            Level::Near => NEAR,
            Level::Mid => 1,
        }
    }
}

/// A species' drawing colours, sRGB `0xRRGGBB`: today's stand colours (`stand.rs`) and its
/// cured straw (`SpeciesConfig::cured_srgb`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colours {
    pub wood: u32,
    pub crown: u32,
    pub heart: u32,
    pub straw: u32,
}

/// One covered support face's inputs (plan §3.2). All but `site`, `species` and `colours`
/// are the field's per-face stock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceIn {
    /// The support voxel (solid, its top face covered); `x` wrapped.
    pub site: Site,
    pub species: Species,
    /// Share of the face the species covers, `0..=1`.
    pub cover: f32,
    /// Foliage over its cap `alpha · base`, `0..=1`.
    pub fill: f32,
    /// Base per occupied face over the species' `wood_max`, `0..=1`: the size step.
    pub size: f32,
    pub cured: bool,
    /// The moisture factor `μ` of the last step, `0..=1`.
    pub moisture: f32,
    /// Induced grazing defence, `0..1`.
    pub defence: f32,
    /// Grazed to its floors: no foliage layer holds anything above its refuge.
    pub stripped: bool,
    /// The propagule parcel saved, in whole packages (1: a package is ready to leave).
    pub parcel: f32,
    pub colours: Colours,
}

/// Rise value of a neighbour column with no support face of the species' ground.
pub const NO_GROUND: i8 = i8::MIN;

/// The eight columns around a face, indexed `[dz + 1][dx + 1]` (the centre is the face).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Neighbours {
    /// The same species' cover on the neighbour's face, 0 where there is none.
    pub cover: [[f32; 3]; 3],
    /// The neighbour's support `y` less the face's, clamped; [`NO_GROUND`] where none.
    pub rise: [[i8; 3]; 3],
}

impl Neighbours {
    /// Neighbours all bare (and flat): a face alone.
    pub fn alone() -> Neighbours {
        Neighbours { cover: [[0.0; 3]; 3], rise: [[0; 3]; 3] }
    }
}

/// A cell in the level's units from the low corner of the air cell over the face, sRGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cell {
    pub at: [i32; 3],
    pub rgb: u32,
}

/// What the renderer adds to a face's inputs.
#[derive(Clone, Copy, Default)]
pub struct Env<'a> {
    /// The presentation clock, seconds.
    pub seconds: f32,
    /// The breeze's strength now, `0..` (0: still air), leaning toward +x as the plants'
    /// sway does (`plant_motion`).
    pub wind: f32,
    /// Today's stand cells by the face whose stand placed them (world voxels, offsets as
    /// [`Cell`]): what the control copies. `None` outside the specimen.
    pub today: Option<&'a FxHashMap<Site, Vec<Cell>>>,
}

/// **A look candidate**: a pure rule per covered face.
pub trait CoverLook: Sync {
    /// Its short label (`"G-A"`), the specimen's name for it.
    fn name(&self) -> &'static str;
    /// A few plain words for the sheets' header (`"blade tufts"`).
    fn title(&self) -> &'static str;
    /// The species whose faces it draws; the specimen removes their stands and draws these.
    fn species(&self) -> &'static [Species];
    /// Whether it has a near drawing; without one, [`Level::Mid`] is drawn at every range.
    fn has_near(&self) -> bool {
        true
    }
    /// A specimen whose coarse level is painted directly on the terrain.
    fn meadow(&self) -> Option<&meadow::Meadow> { None }
    /// Optional sRGB paint at local x/z on the top face (unit square), with its mix in the high byte.
    fn ground_colour(&self, _: &FaceIn, _: [f32; 2]) -> Option<u32> {
        None
    }
    /// The face's cells at `level`, appended to `out`.
    fn cells(&self, face: &FaceIn, nb: &Neighbours, level: Level, env: &Env<'_>, out: &mut Vec<Cell>);
}

/// **The control** (plan §3.6): today's stand cells, exactly as the stamp placed them,
/// copied from [`Env::today`] and drawn through the same fine path as the candidates, so a
/// difference between it and a candidate comes from the rule, not from the path.
pub struct Control {
    pub species: &'static [Species],
}

impl CoverLook for Control {
    fn name(&self) -> &'static str {
        "control"
    }
    fn title(&self) -> &'static str {
        "today's stand cells, fine path"
    }
    fn species(&self) -> &'static [Species] {
        self.species
    }
    fn has_near(&self) -> bool {
        false
    }
    fn cells(&self, face: &FaceIn, _: &Neighbours, level: Level, env: &Env<'_>, out: &mut Vec<Cell>) {
        if level != Level::Mid {
            return;
        }
        if let Some(cells) = env.today.and_then(|t| t.get(&face.site)) {
            out.extend_from_slice(cells);
        }
    }
}

pub static CONTROL_GRASS: Control = Control { species: &[Species::Springturf] };

/// The grass candidates (plan §3.3), the control first.
pub static GRASS: &[&dyn CoverLook] = &[&CONTROL_GRASS, &grass::GA, &grass::GB, &grass::GC, &grass::GD, &grass::GE];

/// The grass candidates' rules.
#[path = "cover_looks_grass.rs"]
pub mod grass;

/// Every candidate table: grass, then LOOK-MOSS's.
pub fn all() -> impl Iterator<Item = &'static dyn CoverLook> {
    GRASS.iter().chain(moss::LOOKS.iter()).chain(astra::LOOKS).chain(sward::LOOKS).copied().chain([&meadow::PAINTED as &dyn CoverLook, &meadow::LAYERED])
}

/// The candidate named `name` ([`CoverLook::name`]).
pub fn by_name(name: &str) -> Option<&'static dyn CoverLook> {
    all().find(|l| l.name() == name)
}

/// **A face's fixed hash** for draw `salt`: the rules' only source of variety.
pub fn face_hash(site: Site, salt: u64) -> u64 {
    let mut z = (u64::from(site.x) << 40) ^ (u64::from(site.y) << 20) ^ u64::from(site.z);
    z ^= salt.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    mix(z)
}

/// SplitMix64's finaliser.
pub fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A hash as a draw in `[0, 1)`.
pub fn unit(h: u64) -> f32 {
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// A face's stream of draws: `face_hash(site, salt)`, then each [`Draws::next`] mixed on.
pub struct Draws(u64);

impl Draws {
    pub fn new(site: Site, salt: u64) -> Draws {
        Draws(face_hash(site, salt))
    }
    pub fn next(&mut self) -> u64 {
        self.0 = mix(self.0);
        self.0
    }
    pub fn unit(&mut self) -> f32 {
        unit(self.next())
    }
    /// A draw in `0..n`.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// **A step of a colour** (plan §3.2: lighter and darker steps of the same colour, sRGB):
/// `t < 0` darkens toward black by `-t`, `t > 0` lightens toward white by `t`.
pub fn step(rgb: u32, t: f32) -> u32 {
    let ch = |shift: u32| -> u32 {
        let v = ((rgb >> shift) & 0xFF) as f32;
        let v = if t < 0.0 { v * (1.0 + t) } else { v + (255.0 - v) * t };
        v.round().clamp(0.0, 255.0) as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// sRGB `a` toward `b` by `t`.
pub fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| -> u32 {
        let (x, y) = (((a >> shift) & 0xFF) as f32, ((b >> shift) & 0xFF) as f32);
        (x + (y - x) * t.clamp(0.0, 1.0)).round() as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(site: Site) -> FaceIn {
        FaceIn {
            site,
            species: Species::Springturf,
            cover: 1.0,
            fill: 1.0,
            size: 0.5,
            cured: false,
            moisture: 1.0,
            defence: 0.0,
            stripped: false,
            parcel: 0.0,
            colours: Colours { wood: 1, crown: 2, heart: 3, straw: 4 },
        }
    }

    #[test]
    fn the_control_copies_the_stamped_cells_of_its_own_face_only() {
        let a = Site { x: 3, y: 10, z: 4 };
        let b = Site { x: 4, y: 10, z: 4 };
        let mut today = FxHashMap::default();
        let cells = vec![Cell { at: [0, 0, 0], rgb: 7 }, Cell { at: [-1, 1, 0], rgb: 8 }];
        today.insert(a, cells.clone());
        let env = Env { today: Some(&today), ..Env::default() };
        let mut out = Vec::new();
        CONTROL_GRASS.cells(&face(a), &Neighbours::alone(), Level::Mid, &env, &mut out);
        assert_eq!(out, cells);
        out.clear();
        CONTROL_GRASS.cells(&face(b), &Neighbours::alone(), Level::Mid, &env, &mut out);
        assert!(out.is_empty(), "a face without a stamped stand draws nothing");
        CONTROL_GRASS.cells(&face(a), &Neighbours::alone(), Level::Near, &env, &mut out);
        assert!(out.is_empty(), "the control has no near drawing");
    }

    #[test]
    fn every_candidate_is_found_by_its_own_name_once() {
        for l in all() {
            assert_eq!(all().filter(|m| m.name() == l.name()).count(), 1, "{}", l.name());
            assert!(by_name(l.name()).is_some());
        }
    }
}

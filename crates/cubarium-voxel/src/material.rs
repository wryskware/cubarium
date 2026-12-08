use serde::{Deserialize, Serialize};

/// What a voxel is made of. Solid materials block bodies and free water; only their
/// pore space holds water. `Air` is empty space free water can occupy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, bytemuck::NoUninit)]
#[repr(u8)]
pub enum Material {
    Air = 0,
    /// The impermeable foundation and the deep core. Holds no water.
    Bedrock = 1,
    /// Hard rock: solid, tiny pore capacity, near-zero permeability.
    Rock = 2,
    /// Soil: solid to bodies, holds pore water, lets water infiltrate and drain.
    Soil = 3,
    /// **A built wall of dressed stone** (colony P1, MAT-BUILT; WALL-MATERIALS): solid to
    /// bodies, light, sky and routes like rock, with its own pore numbers
    /// (`[world.materials.stone_wall]`). Plants never root on it. Only the colony builds it;
    /// the generator never places it. Code 4 (MAT-BUILT's one wall; saves by name before
    /// WALL-MATERIALS call it `Wall`).
    #[serde(alias = "Wall")]
    StoneWall = 4,
    /// **A built door** (colony P1, MAT-BUILT): solid by default — to water, light, scent,
    /// every body's motor and every lineage's routes — with its own pore numbers
    /// (`[world.materials.door]`). Its [`Passage`] class is [`Passage::Door`]: the one lineage
    /// that passes doors (the colonist, DOOR-ROUTE) reads the world through
    /// `VoxelView::doors_open`, where [`Material::blocks`]`(true)` makes a door void; to every
    /// other reader it is a wall. Plants never root on it. The generator never places it.
    Door = 5,
    /// **A built wall of timber** (WALL-MATERIALS, Wrysk's Q3 2026-10-22): solid like the stone
    /// wall, its own pore numbers (`[world.materials.timber_wall]`), paid in felled wood.
    TimberWall = 6,
    /// **A built wall of packed earth** (WALL-MATERIALS): solid like the stone wall, its own
    /// pore numbers (`[world.materials.earth_wall]`: compacted soil, so rain soaks it), paid in
    /// dug spoil. Water wears it back to soil (the colony's wear pass).
    EarthWall = 7,
    /// **A covered dirt pile's cell** (DIRT-PILE, Wrysk 2026-10-25: "a dump is uncovered and a
    /// dirt pile they cover so that stuff wont grow and it doesnt get soggy"): spare dug soil the
    /// colony heaps under a cover, easy to take back. Solid to bodies and walkable on top like
    /// soil; its own water rule (`[world.materials.dirt_pile]`, sealed by default: no pore water,
    /// no infiltration, rain runs off it); built, so plants never root or seed on, in or against
    /// it. Only the colony piles it; the generator never places it. Its cell's mass is the spoil
    /// parcel that went in, held as the pile's embodied stock (`cubarium_voxel_colony::pile`).
    DirtPile = 8,
    /// **A cistern's liner** (CISTERN-3; Wrysk, 2026-12-08: "cistern is lined. we can use intial
    /// ship supplied \"plastic film\" or \"liner\" for that"): the ground of a lined pit's floor
    /// and walls with the ship's plastic film laid over it, so the pit's water neither seeps out
    /// nor the ground's in. Solid to bodies, light and routes like the ground it is; its own
    /// water rule (`[world.materials.liner]`, sealed by default: no pore water, no flow through
    /// it); built, so plants never root on, in or against it. Only the colony lays it (over the
    /// ground cell, which it holds as its embodied stock); the generator never places it.
    Liner = 9,
}

/// **A cell's passage class**: what a terrain edit changes for routes and motion. The terrain
/// change record counts an edit as a flip when this changes
/// ([`crate::edit_log::Edit::flips`]), so Air↔Door and Door↔Wall/Rock/Soil all move the
/// solid version and every warm route graph patches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Passage {
    /// Open space: air.
    Void,
    /// Shut to every body and every route.
    Solid,
    /// Solid to everything, as [`Passage::Solid`] is, except to whatever a later slice's
    /// passage predicate lets through it.
    Door,
}

/// The cell the material constants were authored on.
///
/// `permeability_per_s` is a fraction of a cell per second, so reading it as a
/// physical speed only ever made sense at one cell size; this is that size, and it
/// appears exactly once, in [`Materials::conductivity_m_per_s`], as the factor that
/// turns the authored fraction into metres per second. It is **not** a tuning knob
/// and not a world parameter: changing it would rescale every material's
/// conductivity, which is what `permeability_per_s` is for.
pub const REFERENCE_VOXEL_M: f64 = 0.25;

/// The numbers one porous material carries (`[world.materials.rock]`,
/// `[world.materials.soil]`). Air and the bedrock foundation hold no water and have none.
///
/// Authored on the reference 0.25 m cell ([`REFERENCE_VOXEL_M`]); transport reads them
/// through [`Materials::conductivity_m_per_s`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialProps {
    /// Fraction of the voxel's volume that can hold pore water.
    pub pore_capacity: f64,
    /// Fraction of the voxel's pore capacity that can move per second **on the reference
    /// cell**.
    ///
    /// This is a raw authored constant, not a flux and not a rate anything may be
    /// scaled by directly: on its own it says nothing about how fast water actually
    /// moves through a metre of ground, because "the voxel" is the discretisation
    /// and not the physics. Use [`Materials::conductivity_m_per_s`] for every
    /// transport term (`design/handoffs/voxel-water-units-2026-09-22.md`, package
    /// 1c); the only other legitimate reading of this number is as the constant
    /// `conductivity_m_per_s` is authored from.
    pub permeability_per_s: f64,
    /// Fraction of the pore capacity the material holds against gravity. Only pore
    /// water above this drains downward; the rest stays put until it evaporates or a
    /// plant takes it.
    ///
    /// Soil **0.65**: drained soil keeps 0.65 × 0.35 = 22.75 % of its volume in water,
    /// the middle of the 20–25 % a loam holds
    /// (`design/handoffs/voxel-plant-viability-2026-09-23.md`, W). It was 0.25, 8.75 % —
    /// sand — and plants starved in full light on drained ground. Rock keeps its crevice
    /// 0.5: nothing measured argues for moving it.
    pub field_capacity: f64,
    /// Fraction of the pore capacity held too tightly for roots to draw. Pore water
    /// between this and [`MaterialProps::field_capacity`] is what drained ground offers a
    /// plant.
    ///
    /// Soil **0.28**: 0.28 × 0.35 = 9.8 % of the volume is held below it, the ~10 % a
    /// loam keeps from roots, which leaves 13 % of the volume — 0.37 of the pores — for
    /// plants between a shower and the wilting point. Rock's 0.2 is the provisional
    /// crevice number, under its field capacity as the rule needs.
    pub wilting_point: f64,
}

impl MaterialProps {
    /// Air and bedrock: no pore space, no flow.
    pub const NONE: MaterialProps = MaterialProps {
        pore_capacity: 0.0,
        permeability_per_s: 0.0,
        field_capacity: 0.0,
        wilting_point: 0.0,
    };
    /// Hard rock: solid, tiny pore capacity, near-zero permeability.
    pub const ROCK: MaterialProps = MaterialProps {
        pore_capacity: 0.02,
        permeability_per_s: 0.001,
        field_capacity: 0.5,
        wilting_point: 0.2,
    };
    /// Soil: solid to bodies, holds pore water, lets water infiltrate and drain.
    pub const SOIL: MaterialProps = MaterialProps {
        pore_capacity: 0.35,
        permeability_per_s: 0.2,
        field_capacity: 0.65,
        wilting_point: 0.28,
    };
    /// **A dressed-stone wall**: rock's crevice numbers (it is dug rock, dressed and laid), so
    /// it passes water as little as the rock it stands in. MAT-BUILT's interim wall.
    pub const STONE_WALL: MaterialProps = MaterialProps::ROCK;
    /// **Sawn planks**: radiata pine stores water but passes it slowly across the grain.
    /// The parameter registry records the measurements and conversions.
    pub const TIMBER_WALL: MaterialProps = MaterialProps {
        pore_capacity: 0.753,
        permeability_per_s: 7.3e-8,
        field_capacity: 0.151,
        wilting_point: 0.061,
    };
    /// **A packed-earth wall** (WALL-MATERIALS, interim): soil rammed to about 1.9 t/m³ from the
    /// ~1.4 of dug ground, so its pores shrink from soil's 0.35 to **0.25** of the volume
    /// (1 − 1.9/2.65 grain density ≈ 0.28; a rammed-earth range of 0.2–0.3) and water moves
    /// through it a tenth as fast (**0.02**: compaction cuts conductivity by one to two orders);
    /// it holds water as loam does (soil's field capacity and wilting point).
    pub const EARTH_WALL: MaterialProps = MaterialProps {
        pore_capacity: 0.25,
        permeability_per_s: 0.02,
        field_capacity: 0.65,
        wilting_point: 0.28,
    };
    /// **Interim** built door: sealed, no pore space and no flow, so water stands against a
    /// shut door as against bedrock.
    pub const DOOR: MaterialProps = MaterialProps::NONE;
    /// **A covered dirt pile** (DIRT-PILE): its cover keeps rain out, so no pore space and no
    /// flow; the soil under the cover stays as dry as it went in.
    pub const DIRT_PILE: MaterialProps = MaterialProps::NONE;
    /// **A cistern's liner** (CISTERN-3): plastic film over the pit's ground passes no water
    /// either way, so no pore space and no flow: water stands against it as against bedrock.
    pub const LINER: MaterialProps = MaterialProps::NONE;
}

/// `[world.materials]`: what the porous and the built materials hold and how fast they pass
/// water.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Materials {
    /// Hard rock.
    pub rock: MaterialProps,
    /// Soil.
    pub soil: MaterialProps,
    /// A dressed-stone wall's water rule ([`MaterialProps::STONE_WALL`]).
    #[serde(alias = "wall")]
    pub stone_wall: MaterialProps,
    /// A built door's water rule (interim; [`MaterialProps::DOOR`], sealed).
    pub door: MaterialProps,
    /// A timber wall's water rule ([`MaterialProps::TIMBER_WALL`]).
    pub timber_wall: MaterialProps,
    /// A packed-earth wall's water rule ([`MaterialProps::EARTH_WALL`]).
    pub earth_wall: MaterialProps,
    /// A covered dirt pile's water rule ([`MaterialProps::DIRT_PILE`], sealed).
    pub dirt_pile: MaterialProps,
    /// A cistern liner's water rule ([`MaterialProps::LINER`], sealed).
    pub liner: MaterialProps,
}

impl Materials {
    /// The numbers every world had before they were knobs.
    pub const DEFAULT: Materials = Materials {
        rock: MaterialProps::ROCK,
        soil: MaterialProps::SOIL,
        stone_wall: MaterialProps::STONE_WALL,
        door: MaterialProps::DOOR,
        timber_wall: MaterialProps::TIMBER_WALL,
        earth_wall: MaterialProps::EARTH_WALL,
        dirt_pile: MaterialProps::DIRT_PILE,
        liner: MaterialProps::LINER,
    };

    /// One material's numbers (`Air` and `Bedrock` have none).
    #[inline]
    pub fn props(&self, m: Material) -> &MaterialProps {
        match m {
            Material::Air | Material::Bedrock => &MaterialProps::NONE,
            Material::Rock => &self.rock,
            Material::Soil => &self.soil,
            Material::StoneWall => &self.stone_wall,
            Material::Door => &self.door,
            Material::TimberWall => &self.timber_wall,
            Material::EarthWall => &self.earth_wall,
            Material::DirtPile => &self.dirt_pile,
            Material::Liner => &self.liner,
        }
    }

    /// Fraction of the voxel's volume that can hold pore water.
    #[inline]
    pub fn pore_capacity(&self, m: Material) -> f64 {
        self.props(m).pore_capacity
    }

    /// See [`MaterialProps::permeability_per_s`].
    #[inline]
    pub fn permeability_per_s(&self, m: Material) -> f64 {
        self.props(m).permeability_per_s
    }

    /// See [`MaterialProps::field_capacity`].
    #[inline]
    pub fn field_capacity(&self, m: Material) -> f64 {
        self.props(m).field_capacity
    }

    /// See [`MaterialProps::wilting_point`].
    #[inline]
    pub fn wilting_point(&self, m: Material) -> f64 {
        self.props(m).wilting_point
    }

    /// **Hydraulic conductivity in metres per second**: how fast water moves through
    /// this material, with no cell in it.
    ///
    /// Every permeability-driven flux in the solver is `K · A · dt` — a conductivity
    /// times the shared face area in m² times the timestep. Before package 1c the
    /// solver instead moved `permeability_per_s · dt · pore_capacity · voxel_volume`,
    /// a *fraction of a cell* per tick, so the physical speed of infiltration,
    /// drainage and the aquifer exchange halved when the cell halved and the panel's
    /// 0.125 m ring drained at half the rate the 0.25 m one did (D5,
    /// `design/handoffs/voxel-small-collapse-2026-09-22.md`). Decision §7: authored
    /// geometry and transport are in metres and the cell is the discretisation.
    ///
    /// The conversion is `permeability_per_s · pore_capacity · REFERENCE_VOXEL_M`,
    /// which is the same number the old form produced on a 0.25 m cell — chosen so
    /// the reference grid is unchanged, digit for digit, and nothing is retuned.
    /// Soil is 0.0175 m/s, Rock 5e-6 m/s.
    #[inline]
    pub fn conductivity_m_per_s(&self, m: Material) -> f64 {
        self.permeability_per_s(m) * self.pore_capacity(m) * REFERENCE_VOXEL_M
    }
}

impl Default for Materials {
    fn default() -> Materials {
        Materials::DEFAULT
    }
}

impl Material {
    /// Every material, in the order of its discriminant.
    pub const ALL: [Material; 10] = [
        Material::Air,
        Material::Bedrock,
        Material::Rock,
        Material::Soil,
        Material::StoneWall,
        Material::Door,
        Material::TimberWall,
        Material::EarthWall,
        Material::DirtPile,
        Material::Liner,
    ];

    /// The three built walls (WALL-MATERIALS): timber, dressed stone, packed earth.
    pub const WALLS: [Material; 3] = [Material::TimberWall, Material::StoneWall, Material::EarthWall];

    pub fn is_solid(self) -> bool {
        !matches!(self, Material::Air)
    }

    /// The cell's [`Passage`] class. A door is solid ([`Material::is_solid`]) and its own class.
    #[inline]
    pub fn passage(self) -> Passage {
        match self {
            Material::Air => Passage::Void,
            Material::Bedrock
            | Material::Rock
            | Material::Soil
            | Material::StoneWall
            | Material::TimberWall
            | Material::EarthWall
            | Material::DirtPile
            | Material::Liner => Passage::Solid,
            Material::Door => Passage::Door,
        }
    }

    /// **DOOR-ROUTE: the passage predicate** — whether the cell blocks a reader that
    /// `passes_doors` or not: void never blocks, solid always does, and a door blocks every
    /// reader but one that passes doors (the colonist lineage alone). `blocks(false)` is
    /// [`Material::is_solid`]. The one test a door-passing lineage's route graph (its L0 bits
    /// and standable faces) and its motor read solidity by, through the door-open column
    /// bits it builds (`VoxelView::doors_open`).
    #[inline]
    pub fn blocks(self, passes_doors: bool) -> bool {
        match self.passage() {
            Passage::Void => false,
            Passage::Solid => true,
            Passage::Door => !passes_doors,
        }
    }

    /// Whether the colony builds it: a wall (of any of the three), a door, a covered dirt
    /// pile's cell or a cistern's liner. Plants never establish on, in or against a built cell,
    /// and the generator never places one.
    #[inline]
    pub fn is_built(self) -> bool {
        matches!(self, Material::StoneWall | Material::Door | Material::TimberWall | Material::EarthWall | Material::DirtPile | Material::Liner)
    }

    /// Whether it is one of the three built walls (not a door).
    #[inline]
    pub fn is_wall(self) -> bool {
        matches!(self, Material::StoneWall | Material::TimberWall | Material::EarthWall)
    }

    /// Its lower-case name, as the console, the session's API and `game/README.md` spell it.
    pub fn name(self) -> &'static str {
        match self {
            Material::Air => "air",
            Material::Bedrock => "bedrock",
            Material::Rock => "rock",
            Material::Soil => "soil",
            Material::StoneWall => "stone_wall",
            Material::Door => "door",
            Material::TimberWall => "timber_wall",
            Material::EarthWall => "earth_wall",
            Material::DirtPile => "dirt_pile",
            Material::Liner => "liner",
        }
    }

    /// The material [`Material::name`] spells, if any.
    pub fn from_name(name: &str) -> Option<Material> {
        Material::ALL.into_iter().find(|m| m.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Material; 10] = Material::ALL;

    /// A config written before WALL-MATERIALS names the stone wall's water rule `wall`: it
    /// still loads, into `stone_wall`.
    #[test]
    fn the_old_wall_key_loads_as_the_stone_wall() {
        let mut row = Materials::DEFAULT.stone_wall;
        row.pore_capacity = 0.0123;
        let text = format!("[wall]\n{}", toml::to_string(&row).expect("a row"));
        let m: Materials = toml::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(m.stone_wall, row);
        assert_eq!(m.rock, Materials::DEFAULT.rock, "the other rows keep their defaults");
    }

    /// Every material that holds water holds some of it against gravity, and roots can
    /// draw some of what it holds: `0 < wilting_point < field_capacity < 1`.
    #[test]
    fn every_porous_material_orders_its_wilting_point_under_its_field_capacity() {
        for m in ALL
            .into_iter()
            .filter(|m| Materials::DEFAULT.pore_capacity(*m) > 0.0)
        {
            let (wp, fc) = (
                Materials::DEFAULT.wilting_point(m),
                Materials::DEFAULT.field_capacity(m),
            );
            assert!(
                0.0 < wp && wp < fc && fc < 1.0,
                "{m:?}: wilting point {wp}, field capacity {fc}"
            );
        }
    }

    /// Drained soil holds loam-like water: 20–25 % of its volume after drainage, about
    /// 10 % of it below the wilting point (the plant-viability brief's decision,
    /// `design/handoffs/voxel-plant-viability-2026-09-23.md`, W). Sand holds ~9 %.
    #[test]
    fn drained_soil_holds_a_loam_share_of_its_volume() {
        let s = Material::Soil;
        let retained = Materials::DEFAULT.field_capacity(s) * Materials::DEFAULT.pore_capacity(s);
        let locked = Materials::DEFAULT.wilting_point(s) * Materials::DEFAULT.pore_capacity(s);
        assert!(
            (0.20..=0.25).contains(&retained),
            "drained soil holds {retained} of its volume"
        );
        assert!(
            (0.08..=0.12).contains(&locked),
            "{locked} of its volume is held below the wilting point"
        );
    }
}

crate::heap_struct!(Material {});

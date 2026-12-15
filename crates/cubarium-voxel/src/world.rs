use anyhow::{bail, ensure};
use serde::{Deserialize, Serialize};

use crate::{Config, Ledger, Material};

/// The sky-visibility fan: `(dx, dy, dz, weight)` for each of 17 rays. The zenith
/// carries weight 1 and each elevated ray the sine of its elevation, which is the
/// cosine weighting of a hemispherical integral sampled at two rings. Written out
/// rather than computed so the table is exactly symmetric under negating `dx`: an `x`
/// reflection of a fixture reflects its sky visibility exactly.
///
/// Public so a reader that casts the same fan elsewhere (the lit tier's GPU sky bake,
/// `crates/cubarium/src/sink/gpu/light.rs`) marches exactly these rays.
pub const RAY_FAN: [(f64, f64, f64, f64); 17] = [
    // Zenith.
    (0.0, 1.0, 0.0, 1.0),
    // Eight azimuths at 60 degrees of elevation, weight sin 60.
    (0.5, 0.8660254037844386, 0.0, 0.8660254037844386),
    (
        0.3535533905932738,
        0.8660254037844386,
        0.3535533905932738,
        0.8660254037844386,
    ),
    (0.0, 0.8660254037844386, 0.5, 0.8660254037844386),
    (
        -0.3535533905932738,
        0.8660254037844386,
        0.3535533905932738,
        0.8660254037844386,
    ),
    (-0.5, 0.8660254037844386, 0.0, 0.8660254037844386),
    (
        -0.3535533905932738,
        0.8660254037844386,
        -0.3535533905932738,
        0.8660254037844386,
    ),
    (0.0, 0.8660254037844386, -0.5, 0.8660254037844386),
    (
        0.3535533905932738,
        0.8660254037844386,
        -0.3535533905932738,
        0.8660254037844386,
    ),
    // The same eight at 30 degrees, weight sin 30.
    (0.8660254037844386, 0.5, 0.0, 0.5),
    (0.6123724356957946, 0.5, 0.6123724356957946, 0.5),
    (0.0, 0.5, 0.8660254037844386, 0.5),
    (-0.6123724356957946, 0.5, 0.6123724356957946, 0.5),
    (-0.8660254037844386, 0.5, 0.0, 0.5),
    (-0.6123724356957946, 0.5, -0.6123724356957946, 0.5),
    (0.0, 0.5, -0.8660254037844386, 0.5),
    (0.6123724356957946, 0.5, -0.6123724356957946, 0.5),
];

/// The fan's march step, voxels: each ray of [`RAY_FAN`] samples the voxel at `t = k · RAY_STEP`
/// along it, `k = 1, 2, …` ([`VoxelView::sky_visibility`]).
pub const RAY_STEP: f64 = 0.25;

// A torus samples whole-cell offsets, so every face takes the same path translated
// to its own column. Keep just the distinct cells the quarter steps land in. This
// is geometry only: the material test is still live, including after a terrain edit.
// Bound the shared table, using the ordinary march on taller worlds.
const SKY_PATH_ROWS: u32 = 512;
type SkyOffset = (i16, u16, i16);
static SKY_PATHS: std::sync::LazyLock<[Vec<SkyOffset>; RAY_FAN.len()]> = std::sync::LazyLock::new(|| {
    RAY_FAN.map(|(dx, dy, dz, _)| {
        let mut path = Vec::new();
        for k in 1u32.. {
            let t = RAY_STEP * f64::from(k);
            let rise = dy * t;
            if rise >= f64::from(SKY_PATH_ROWS) {
                break;
            }
            let cell = (
                (0.5 + dx * t).floor() as i16,
                rise.floor() as u16,
                (0.5 + dz * t).floor() as i16,
            );
            if path.last() != Some(&cell) {
                path.push(cell);
            }
        }
        path
    })
});

/// A frontend or a test changes the world only through these. Every one of them takes
/// effect at the moment [`World::apply`] is called, paused or not, and `apply` returns
/// the volume in cubic metres it accepted — see there for the receipt contract.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// One rain event: `volume_m3` spread now over the sky-exposed cells, sharing it
    /// evenly and handing what a full cell refuses to the others. A non-finite or
    /// non-positive volume is refused whole and nothing is booked.
    RainPulse { volume_m3: f64 },
    /// Add free water into one voxel, clipped to its remaining void space. `apply`
    /// returns the volume accepted; the rest is refused, and a non-finite or negative
    /// volume is refused whole with nothing booked.
    AddWater {
        x: i64,
        y: u32,
        z: u32,
        volume_m3: f64,
    },
    /// Replace a voxel's material, preserving the water volume the voxel held.
    ///
    /// Its free and pore water are converted to cubic metres first, then the new
    /// material keeps what fits: air keeps free water up to its void, soil and rock keep
    /// pore water up to their own pore capacity, and a solid turned to air releases its
    /// pore water as free water. The rest is displaced to the nearest void with room —
    /// wrapped face-adjacent void path distance, sharing equally among equal-distance
    /// recipients before any farther one — and only volume with no reachable room at all
    /// is booked as `Ledger::displaced_out`.
    SetMaterial {
        x: i64,
        y: u32,
        z: u32,
        material: Material,
    },
    /// Take pore water out of one voxel: the plant layer's one bounded withdrawal.
    ///
    /// Capped by the stock actually in that voxel, so a whole stand of plants asking
    /// for more than the soil holds gets the soil's water and no more. `apply` returns
    /// the accepted volume as a **negative** number — the [`Command::ChargeAquifer`]
    /// withdrawal convention — and books it as [`Ledger::transpiration_out`], a loss:
    /// transpired water leaves the world. A non-finite or negative volume is refused
    /// whole with nothing booked, and a voxel with no pore capacity (air, bedrock)
    /// accepts nothing and books nothing.
    WithdrawPore {
        x: i64,
        y: u32,
        z: u32,
        volume_m3: f64,
    },
    /// Add water to the lumped atmosphere store: the closed budget's "make it rain"
    /// lever, which puts water aloft for the next shower to bring down rather than
    /// dropping it on the world now.
    ///
    /// Booked as [`Ledger::user_atmosphere_in`] and counted in `atmosphere_in`, so the
    /// store's own residual stays zero and the world's total water rises by exactly this
    /// much. Refused whole — nothing booked — on a non-finite or non-positive volume, or
    /// on an **open-budget** world, which has no atmosphere to add to.
    AddAtmosphere { volume_m3: f64 },
    /// Add to (or, negative, remove from) the aquifer store. A withdrawal is capped by
    /// the stock actually there, and `apply` returns it as a negative volume.
    ChargeAquifer { volume_m3: f64 },
    /// Take free water out of one voxel (the map editor's drain): `AddWater`'s mirror.
    ///
    /// Capped by the free water in that cell. `apply` returns the amount taken as a
    /// **negative** number — the [`Command::ChargeAquifer`] withdrawal convention — and books
    /// it as `Ledger::user_in -= taken`. Refused whole, with nothing booked, for a
    /// non-finite or negative volume or `y`/`z` out of range; `x` wraps.
    RemoveWater {
        x: i64,
        y: u32,
        z: u32,
        volume_m3: f64,
    },
    /// Open or close the named outlet.
    SetOutlet { open: bool },
}

/// **One cell of a dig or build order** ([`World::apply_batch`]): `(x, y, z)` (x wraps, as
/// [`Command::SetMaterial`]'s) becomes `material`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellEdit {
    pub x: i64,
    pub y: u32,
    pub z: u32,
    pub material: Material,
}

/// What [`World::apply_batch`] committed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Committed {
    /// Cells whose material changed (each once, however often the order wrote it).
    pub changed: usize,
    /// Of those, the cells that turned solid or void.
    pub flips: usize,
    /// The world's terrain and solid versions after the batch.
    pub terrain_version: u64,
    pub solid_version: u64,
}

/// Read-only access to the world for drawing and inspection. Borrowed from a `World`;
/// never owned by a renderer.
#[derive(Clone, Copy, Debug)]
pub struct VoxelView<'a> {
    pub config: &'a Config,
    /// One entry per voxel in `Config::index` order.
    pub material: &'a [Material],
    /// Free water as a fraction of the voxel's void volume, `0..=1`. Zero in solids.
    pub free: &'a [f64],
    /// The soil's pore water, in buckets per (column, soil run, layer) ([`crate::soil`]):
    /// read through [`VoxelView::pore`], the one read every consumer uses. `None` for a
    /// view of terrain alone, which reads no pore water anywhere.
    soil: Option<&'a crate::soil::Soil>,
    pub tick: u64,
    /// Counts committed material changes. A reader that caches anything derived from
    /// the terrain alone — sky visibility, support faces — recomputes when this moves
    /// and never otherwise.
    pub terrain_version: u64,
    /// Counts committed **passage-class changes** (between void, solid and door): the version
    /// the route graph keys on. A soil ↔ rock change moves
    /// `terrain_version` and not this ([`crate::edit_log`]).
    pub solid_version: u64,
    pub ledger: &'a Ledger,
    /// Aquifer store in cubic metres.
    pub aquifer_m3: f64,
    /// The lumped atmosphere store in cubic metres; zero under the open budget. The
    /// **vapour**: the cloud stage keeps condensed water apart, in `cloud_m3`.
    pub atmosphere_m3: f64,
    /// The cloud store (CORE-SEASON), cubic metres: water aloft past saturation.
    pub cloud_m3: f64,
    /// The Core's reservoir (CORE-SEASON), cubic metres: groundwater the spring's pump
    /// draws on. An in-world store, in [`VoxelView::stored_m3`].
    pub reservoir_m3: f64,
    /// Whether the named outlet is exporting.
    pub outlet_open: bool,
    /// The outlet cell `(x, y, z)`, if the world names one.
    pub outlet: Option<(u32, u32, u32)>,
    /// The spring cell `(x, y, z)`, if the world names one.
    pub spring: Option<(u32, u32, u32)>,
    /// The weather and the time of day, for drawing: the pinned seam
    /// ([`crate::weather`]).
    pub weather: crate::weather::WeatherView,
    /// Every column's solid cells as bits, the world's [`SolidColumns`]: what
    /// [`VoxelView::is_support`], [`VoxelView::is_solid`] and the column queries read.
    /// Column-major words of 128 rows each, for any world height.
    /// Empty during generation, when readers test `material` directly.
    solid: &'a [u128],
    /// DOOR-ROUTE: every column's cells that block a reader passing doors
    /// ([`Material::blocks`]`(true)`: the solid bits with each door cleared), the world's
    /// [`SolidColumns::open`]; empty while the world has never held a door (the bits are then
    /// `solid` itself). What [`VoxelView::doors_open`] reads instead of `solid`.
    open: &'a [u128],
    /// DOOR-ROUTE: whether this view reads a door as void ([`VoxelView::doors_open`]): its
    /// solid bits are `open`, and the direct test over `material` is [`Material::blocks`].
    passes_doors: bool,
    /// The world's wet set — every void cell holding free water — when it is trusted
    /// (not between a load and the first step). Read through [`VoxelView::wet_cells`].
    wet: Option<&'a crate::sparse::CellSet>,
    /// The world's sky memo; `None` for a terrain-only view, which computes every time.
    sky_memo: Option<&'a SkyMemo>,
    /// The world's edit log; `None` for a terrain-only view.
    solid_log: Option<&'a crate::edit_log::SolidLog>,
    /// The free water's change journal ([`crate::water_journal`]); `None` for a terrain-only
    /// view.
    free_journal: Option<&'a crate::water_journal::WaterJournal>,
}

/// Lets a layer saving independently of the world omit a map invalidated by
/// a passage edit. The overlap reader shares its live world's revision.
#[derive(Clone, Debug)]
pub struct PassageStamp {
    revision: std::sync::Arc<std::sync::atomic::AtomicU64>,
    at: u64,
}

impl PassageStamp {
    pub fn current(&self) -> bool {
        self.at == self.revision.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl<'a> VoxelView<'a> {
    /// Runtime world identity and terrain revision for caches of material-derived data.
    /// A clone or decoded world has a fresh identity; a terrain-only view has none.
    pub fn terrain_cache_key(&self) -> Option<(u64, u64)> {
        self.sky_memo.map(|memo| (memo.id, self.terrain_version))
    }

    /// Runtime world identity and **solid version**, for caches of data derived from
    /// passage class (the route graph): moves when a cell changes between void, solid and
    /// door. `None` for a terrain-only view, like [`VoxelView::terrain_cache_key`].
    pub fn solid_cache_key(&self) -> Option<(u64, u64)> {
        self.sky_memo.map(|memo| (memo.id, self.solid_version))
    }

    /// Reconstruct a sampler's old passage geometry for snapshot restoration.
    /// If the bounded journal has expired, provide a placeholder tagged with
    /// the expired revision. Its next terrain check must take the whole rebuild.
    pub fn with_route_terrain<T>(&self, revision: u64, read: impl FnOnce(&VoxelView<'_>) -> T) -> T {
        if self.solid_version == revision { return read(self); }
        let mut prior = *self;
        prior.solid_version = revision;
        let Some(log) = self.solid_log.filter(|log| log.since(revision).is_some()) else {
            return read(&prior);
        };
        let mut material = self.material.to_vec();
        log.rewind(revision, &mut material).expect("validated terrain journal");
        let mut prior = VoxelView::of_terrain(self.config, &material, self.ledger);
        // Terrain exporters may inspect the standing depth even for an
        // unlimited wade. The restored mask below owns the historical read.
        prior.free = self.free;
        prior.sky_memo = self.sky_memo;
        prior.solid_version = revision;
        prior.solid_log = Some(log);
        read(&prior)
    }

    /// Watch the passage geometry this view reads, including after the borrow ends.
    pub fn passage_stamp(&self) -> Option<PassageStamp> {
        Some(PassageStamp { revision: self.sky_memo?.passage_revision.clone(), at: self.solid_version })
    }

    /// The cells whose passage class changed after solid version `v`, oldest first, or `None`
    /// when the log has lost some of them (or this view has no log): rebuild globally
    /// ([`crate::edit_log::TerrainLog::since`]).
    pub fn solid_changes_since(&self, v: u64) -> Option<impl Iterator<Item = usize> + 'a> {
        self.solid_log?.since(v)
    }

    /// **The material diffs after terrain version `v`**, oldest batch first, each batch in
    /// chunk order; `None` when the record has lost some of them (or this view has none):
    /// rebuild globally ([`crate::edit_log::TerrainLog::edits_since`]).
    pub fn terrain_changes_since(&self, v: u64) -> Option<impl Iterator<Item = crate::edit_log::Edit> + 'a> {
        self.solid_log?.edits_since(v, self.terrain_version)
    }

    /// The free water journal's key `(identity, version)` now
    /// ([`crate::water_journal::WaterJournal::key`]): store it beside a full read of `free`.
    /// `None` for a terrain-only view.
    pub fn free_water_key(&self) -> Option<(u64, u64)> {
        self.free_journal.map(|j| j.key())
    }

    /// **The bricks whose free water changed since key `since`**
    /// ([`crate::water_journal::WaterJournal::changes_since`]); `None`: read all of `free`.
    pub fn free_water_changes_since(&self, since: (u64, u64)) -> Option<crate::water_journal::TileChanges> {
        self.free_journal?.changes_since(since)
    }

    /// The pore water journal's key `(identity, version)` now; `None` for a view without soil.
    pub fn soil_water_key(&self) -> Option<(u64, u64)> {
        self.soil.map(|s| s.journal().key())
    }

    /// **The bricks whose pore water changed since key `since`**; `None`: read all of it.
    pub fn soil_water_changes_since(&self, since: (u64, u64)) -> Option<crate::water_journal::TileChanges> {
        self.soil?.journal().changes_since(since)
    }

    /// The Cubarium year at this view's tick ([`crate::weather::Climate::year`]): what the
    /// fauna and flora read for their seasons.
    pub fn year(&self) -> Option<crate::weather::Year> {
        self.config.climate.year(&self.config.day, self.tick)
    }

    /// The Core's dry-season clock state at this view's tick
    /// ([`crate::weather::Climate::dry_season_clock`]).
    pub fn dry_season_clock(&self) -> crate::weather::DrySeasonClock {
        self.config.climate.dry_season_clock(&self.config.day, self.config.seed, self.tick)
    }

    /// **DOOR-ROUTE: this view as a lineage that passes doors reads it** (the colonist's):
    /// every solidity query — [`VoxelView::is_solid`], [`VoxelView::is_support`], the column
    /// queries, the wet-over-solid masks — answers by [`Material::blocks`]`(true)`, so a door
    /// is void and every other cell what it is. Water, pore water, the versions and the edit
    /// log are this view's. On a world that has never held a door it is this view, bit for
    /// bit.
    #[inline]
    pub fn doors_open(&self) -> VoxelView<'a> {
        let mut v = *self;
        v.passes_doors = true;
        if !self.open.is_empty() {
            v.solid = self.open;
        }
        v
    }

    /// DOOR-ROUTE: whether this view reads a door as void ([`VoxelView::doors_open`]).
    #[inline]
    pub fn passes_doors(&self) -> bool {
        self.passes_doors
    }

    /// DOOR-ROUTE: whether a door-passing reader may read this world differently from any
    /// other: the world has held a door since its column bits were last rebuilt (or this
    /// view keeps no bits, and cannot tell). False on a door-free world, where
    /// [`VoxelView::doors_open`] reads exactly this view.
    #[inline]
    pub fn may_hold_doors(&self) -> bool {
        !self.open.is_empty() || (self.solid.is_empty() && self.material.contains(&Material::Door))
    }

    /// Whether material `m` blocks this view's reader ([`Material::blocks`]): the direct
    /// test the column bits stand for.
    #[inline]
    fn blocks(&self, m: Material) -> bool {
        m.blocks(self.passes_doors)
    }
}

impl<'a> VoxelView<'a> {
    /// A view of terrain alone, for a reader that holds a copy of `material` off the world
    /// (the renderer's sky plane): no water, no stores, and no solid mask, so every support
    /// and column query takes the direct test over `material`.
    pub fn of_terrain(config: &'a Config, material: &'a [Material], ledger: &'a Ledger) -> Self {
        VoxelView {
            config,
            material,
            free: &[],
            soil: None,
            tick: 0,
            terrain_version: 0,
            solid_version: 0,
            ledger,
            aquifer_m3: 0.0,
            atmosphere_m3: 0.0,
            cloud_m3: 0.0,
            reservoir_m3: 0.0,
            outlet_open: false,
            outlet: None,
            spring: None,
            weather: crate::weather::WeatherView::CLEAR_NOON,
            solid: &[],
            open: &[],
            passes_doors: false,
            wet: None,
            sky_memo: None,
            solid_log: None,
            free_journal: None,
        }
    }

    /// Every cell holding free water (`Config::index`), into `out`, in no particular
    /// order: the cache the water phases keep, read-only. False, with `out` empty, when
    /// the view has no trusted set (a terrain-only view, or a world loaded and not yet
    /// stepped): the reader then looks at `free` itself.
    pub fn wet_cells(&self, out: &mut Vec<usize>) -> bool {
        out.clear();
        let Some(set) = self.wet else { return false };
        match set.columns() {
            Some(cols) => {
                let plane = self.config.width as usize * self.config.depth as usize;
                let words = (self.config.height as usize).div_ceil(MASK_ROWS);
                for (col, masks) in cols.chunks_exact(words).enumerate() {
                    for y in cubarium_rules::water::mask_rows(masks) {
                        out.push(y * plane + col);
                    }
                }
            }
            None => out.extend(set.members()),
        }
        true
    }
}

impl<'a> VoxelView<'a> {
    /// PATH-S4: **every cell holding free water over a solid cell** — the cell over a
    /// support face with water standing on it — into `out` (`Config::index`), column by
    /// column: the wet and solid column masks, including word carries, so the
    /// water's volume is never listed. False, with `out` empty, when the view has no trusted
    /// wet set or no solid masks: the reader then
    /// looks at `free` itself.
    pub fn wet_over_solid(&self, out: &mut Vec<usize>) -> bool {
        out.clear();
        let Some(cols) = self.wet.and_then(|set| set.columns()) else { return false };
        let plane = self.config.width as usize * self.config.depth as usize;
        let words = (self.config.height as usize).div_ceil(128);
        if self.solid.len() != plane * words || cols.len() != self.solid.len() {
            return false;
        }
        for (col, (wet, solid)) in cols.chunks_exact(words).zip(self.solid.chunks_exact(words)).enumerate() {
            for j in 0..words {
                let below = (solid[j] << 1) | if j == 0 { 0 } else { solid[j - 1] >> 127 };
                let mut m = wet[j] & below;
                while m != 0 {
                    out.push((j * 128 + m.trailing_zeros() as usize) * plane + col);
                    m &= m - 1;
                }
            }
        }
        true
    }

    /// PATH-S5: the two masks [`VoxelView::wet_over_solid`] reads, `ceil(height / 128)` words per column
    /// (`z · width + x`, word `y / 128`, bit `y % 128`): the wet set's and the solid cells'. `None`
    /// exactly when [`VoxelView::wet_over_solid`] returns false.
    pub fn wet_solid_masks(&self) -> Option<(&'a [u128], &'a [u128])> {
        let cols = self.wet.and_then(|set| set.columns())?;
        let plane = self.config.width as usize * self.config.depth as usize;
        (self.solid.len() == plane * (self.config.height as usize).div_ceil(128)
            && cols.len() == self.solid.len()).then_some((cols, self.solid))
    }
}

/// Rows per word of the column-major masks (any number of words per column).
pub const SOLID_MASK_ROWS: u32 = 128;

/// `x` wrapped into `0..width` without a division when it is already there, which it
/// nearly always is: `Config::index`'s wrap, for the per-column lookups.
#[inline]
fn wrap_x(x: i64, width: u32) -> usize {
    let w = i64::from(width);
    if (0..w).contains(&x) {
        x as usize
    } else {
        x.rem_euclid(w) as usize
    }
}

/// Support bits with the next word carried across the upper edge.
#[inline]
fn support_word(words: &[u128], j: usize, height: u32) -> u128 {
    let above = (words[j] >> 1) | (words.get(j + 1).copied().unwrap_or(0) << 127);
    let below_top = match height.saturating_sub(j as u32 * 128) {
        0 | 1 => 0,
        h if h > 128 => u128::MAX,
        h => (1u128 << (h - 1)) - 1,
    };
    words[j] & !above & below_top
}

/// Rows `lo..=hi` of a column mask; `lo <= hi < 128`.
#[inline]
fn row_range(lo: u32, hi: u32) -> u128 {
    (u128::MAX >> (127 - hi)) & (u128::MAX << lo)
}

impl<'a> VoxelView<'a> {
    /// True if rain is **falling** this tick: the weather's mode is not
    /// [`crate::weather::RainMode::Clear`].
    ///
    /// Under the closed cycle that is a rain event and nothing else:
    /// [`Config::rain_m_per_s`] is the rate a shower falls *at*, not a statement that one
    /// is falling, and it is always positive on a cycling world. Reading it as weather
    /// drew rain streaks on the deployed panel every tick of a world that actually rained
    /// one minute in ten (Wrysk, 2026-09-21). Under the open budget the rain really is
    /// prescribed every tick, and the weather calls it a shower.
    #[inline]
    pub fn is_raining(&self) -> bool {
        self.weather.mode != crate::weather::RainMode::Clear
    }

    #[inline]
    pub fn material_at(&self, x: i64, y: u32, z: u32) -> Material {
        self.material[self.config.index(x, y, z)]
    }
    #[inline]
    pub fn free_at(&self, x: i64, y: u32, z: u32) -> f64 {
        self.free[self.config.index(x, y, z)]
    }
    /// **The pore read**: cell `(x, y, z)`'s pore water as a fraction of its pore capacity,
    /// `0..=1` — 1 in the saturated zone under the water table, its soil bucket's fill above
    /// it ([`crate::soil`]), zero in air and bedrock. See [`VoxelView::pore`].
    #[inline]
    pub fn pore_at(&self, x: i64, y: u32, z: u32) -> f64 {
        self.pore(self.config.index(x, y, z))
    }

    /// **The pore read** by flat index ([`Config::index`]): what the plants' roots, the
    /// animals' ground moisture, the snails' film, the seed gates and every renderer's wet
    /// shading read. Zero for a view without water (a terrain-only view).
    #[inline]
    pub fn pore(&self, i: usize) -> f64 {
        match self.soil {
            Some(soil) => {
                let plane = self.config.width as usize * self.config.depth as usize;
                soil.fill(&self.config.materials, i % plane, (i / plane) as u32)
            }
            None => 0.0,
        }
    }

    /// Whether this view carries pore water at all (a terrain-only view does not).
    #[inline]
    pub fn has_pore(&self) -> bool {
        self.soil.is_some()
    }

    /// The soil buckets this view reads, for a reader that copies them (the renderer's
    /// snapshot) or walks them.
    #[inline]
    pub fn soil(&self) -> Option<&'a crate::soil::Soil> {
        self.soil
    }

    /// This view reading its pore water from `soil` instead: a renderer's copy of the world.
    pub fn with_soil(mut self, soil: &'a crate::soil::Soil) -> Self {
        self.soil = Some(soil);
        self
    }

    /// Every cell's pore read over `start..start + out.len()` (flat indices) into `out`.
    pub fn pore_into(&self, start: usize, out: &mut [f64]) {
        for (k, o) in out.iter_mut().enumerate() {
            *o = self.pore(start + k);
        }
    }
    /// Highest solid voxel in column `(x, z)`, or `None` if the column is all air.
    pub fn surface_y(&self, x: i64, z: u32) -> Option<u32> {
        (0..self.config.height)
            .rev()
            .find(|&y| self.blocks(self.material_at(x, y, z)))
    }
    /// Whether `(x, y, z)` is a **support face**: a solid voxel whose top face is
    /// exposed to void inside the world. Plants stand on these, never on a column's
    /// skyline as such: the skyline solid at `y = height - 1` has no room above it and
    /// is not a support, while a roofed floor is one.
    ///
    /// Read from the world's per-column solid bits ([`SolidColumns`]), one load and a
    /// shift, and the same answer as [`VoxelView::is_support_direct`] in every cell.
    #[inline]
    pub fn is_support(&self, x: i64, y: u32, z: u32) -> bool {
        let c = self.config;
        if !(y + 1 < c.height && z < c.depth) {
            return false;
        }
        match self.solid_column(x, z) {
            Some(m) => {
                let support = (m[y as usize / 128] >> (y % 128)) & 1 != 0
                    && (m[(y + 1) as usize / 128] >> ((y + 1) % 128)) & 1 == 0;
                debug_assert_eq!(support, self.is_support_direct(x, y, z), "({x}, {y}, {z})");
                support
            }
            None => self.is_support_direct(x, y, z),
        }
    }

    /// [`VoxelView::is_support`] read off `material` itself: the definition the lookup is
    /// checked against, and what a world without the lookup answers with.
    pub fn is_support_direct(&self, x: i64, y: u32, z: u32) -> bool {
        let c = self.config;
        y + 1 < c.height
            && z < c.depth
            && self.blocks(self.material_at(x, y, z))
            && !self.blocks(self.material_at(x, y + 1, z))
    }

    /// Whether `(x, y, z)` is solid: `material_at(x, y, z).is_solid()` read from the
    /// column bits. `y` and `z` must be in range, as for [`VoxelView::material_at`].
    #[inline]
    pub fn is_solid(&self, x: i64, y: u32, z: u32) -> bool {
        debug_assert!(y < self.config.height && z < self.config.depth);
        match self.solid_column(x, z) {
            Some(m) => (m[y as usize / 128] >> (y % 128)) & 1 == 1,
            None => self.blocks(self.material_at(x, y, z)),
        }
    }

    /// Whether column `(x, z)` holds a solid anywhere in rows `lo..=hi` (`hi` may run past
    /// the world): `(lo..=hi).any(|y| self.is_solid(x, y, z))` in one mask operation.
    #[inline]
    pub fn solid_in(&self, x: i64, z: u32, lo: u32, hi: u32) -> bool {
        let c = self.config;
        if z >= c.depth || c.height == 0 {
            return false;
        }
        let hi = hi.min(c.height - 1);
        if lo > hi {
            return false;
        }
        match self.solid_column(x, z) {
            Some(m) => (lo / 128..=hi / 128).any(|j| {
                m[j as usize] & row_range(lo.saturating_sub(j * 128), (hi - j * 128).min(127)) != 0
            }),
            None => (lo..=hi).any(|y| self.blocks(self.material_at(x, y, z))),
        }
    }

    /// Column `(x, z)`'s solid bits, when the world keeps them. `z` must be in range.
    #[inline]
    fn solid_column(&self, x: i64, z: u32) -> Option<&[u128]> {
        if self.solid.is_empty() {
            return None;
        }
        let c = self.config;
        let words = (c.height as usize).div_ceil(128);
        let first = (z as usize * c.width as usize + wrap_x(x, c.width)) * words;
        self.solid.get(first..first + words)
    }

    /// The lowest support face of column `(x, z)` in rows `lo..=hi` (`hi` may run past
    /// the world), or `None`: `(lo..=hi).find(|&y| self.is_support(x, y, z))` in one
    /// mask operation.
    #[inline]
    pub fn lowest_support_in(&self, x: i64, z: u32, lo: u32, hi: u32) -> Option<u32> {
        let c = self.config;
        if z >= c.depth || c.height < 2 {
            return None;
        }
        let hi = hi.min(c.height - 2);
        if lo > hi {
            return None;
        }
        let found = match self.solid_column(x, z) {
            Some(m) => {
                (lo / 128..=hi / 128).find_map(|j| {
                    let s = support_word(m, j as usize, c.height)
                        & row_range(lo.saturating_sub(j * 128), (hi - j * 128).min(127));
                    (s != 0).then(|| j * 128 + s.trailing_zeros())
                })
            }
            None => (lo..=hi).find(|&y| self.is_support_direct(x, y, z)),
        };
        debug_assert_eq!(found, (lo..=hi).find(|&y| self.is_support_direct(x, y, z)));
        found
    }

    /// The highest support face of column `(x, z)` in rows `lo..=hi`, or `None`:
    /// `(lo..=hi).rev().find(|&y| self.is_support(x, y, z))` in one mask operation.
    #[inline]
    pub fn highest_support_in(&self, x: i64, z: u32, lo: u32, hi: u32) -> Option<u32> {
        let c = self.config;
        if z >= c.depth || c.height < 2 {
            return None;
        }
        let hi = hi.min(c.height - 2);
        if lo > hi {
            return None;
        }
        let found = match self.solid_column(x, z) {
            Some(m) => {
                (lo / 128..=hi / 128).rev().find_map(|j| {
                    let s = support_word(m, j as usize, c.height)
                        & row_range(lo.saturating_sub(j * 128), (hi - j * 128).min(127));
                    (s != 0).then(|| j * 128 + 127 - s.leading_zeros())
                })
            }
            None => (lo..=hi).rev().find(|&y| self.is_support_direct(x, y, z)),
        };
        debug_assert_eq!(
            found,
            (lo..=hi).rev().find(|&y| self.is_support_direct(x, y, z))
        );
        found
    }

    /// The support face of column `(x, z)` nearest the row `standing`, at most `down`
    /// rows below it or `up` above (clipped to the world), **ties to the higher**; `None`
    /// when there is none. The step rule's own question
    /// (`cubarium_voxel_fauna`'s `step_target_layer`): the nearest face at or above and
    /// the nearest below, one mask operation each.
    #[inline]
    pub fn nearest_support(
        &self,
        x: i64,
        z: u32,
        standing: u32,
        down: u32,
        up: u32,
    ) -> Option<u32> {
        let c = self.config;
        if z >= c.depth {
            return None;
        }
        let lo = standing.saturating_sub(down);
        let hi = standing.saturating_add(up).min(c.height.saturating_sub(1));
        if lo > hi {
            return None;
        }
        if let Some(masks) = self.solid_column(x, z) {
            // Most steps fit in one word, even in a tall world. Select that word
            // once instead of repeating the column lookup for the two searches.
            let top = hi.min(c.height.saturating_sub(2));
            if c.height < 2 || lo > top {
                return None;
            }
            let word = lo / 128;
            if top / 128 != word {
                return self.nearest_support_direct(x, z, standing, down, up);
            }
            let base = word * 128;
            let local_standing = standing.saturating_sub(base);
            let s = support_word(masks, word as usize, c.height) & row_range(lo - base, top - base);
            let at_or_above = s & (u128::MAX << local_standing.min(127));
            let at_or_above = if local_standing > 127 { 0 } else { at_or_above };
            let below = s & !at_or_above;
            let found = match (at_or_above != 0, below != 0) {
                (false, false) => None,
                (true, false) => Some(at_or_above.trailing_zeros()),
                (false, true) => Some(127 - below.leading_zeros()),
                (true, true) => {
                    let (a, b) = (at_or_above.trailing_zeros(), 127 - below.leading_zeros());
                    Some(if a - local_standing <= local_standing - b { a } else { b })
                }
            }.map(|y| base + y);
            debug_assert_eq!(found, self.nearest_support_direct(x, z, standing, down, up));
            return found;
        }
        self.nearest_support_direct(x, z, standing, down, up)
    }

    /// [`VoxelView::nearest_support`] by the column queries (each the walk it stands
    /// for when the world keeps no mask).
    fn nearest_support_direct(
        &self,
        x: i64,
        z: u32,
        standing: u32,
        down: u32,
        up: u32,
    ) -> Option<u32> {
        let c = self.config;
        let lo = standing.saturating_sub(down);
        let hi = standing.saturating_add(up).min(c.height.saturating_sub(1));
        if z >= c.depth || lo > hi {
            return None;
        }
        let above = if standing <= hi {
            self.lowest_support_in(x, z, lo.max(standing), hi)
        } else {
            None
        };
        // A face on the standing row has distance zero: no lower face can beat it.
        // Flat walking probes need not search below the ground they already found.
        if above == Some(standing) {
            return above;
        }
        let below = if standing > lo {
            self.highest_support_in(x, z, lo, (standing - 1).min(hi))
        } else {
            None
        };
        match (above, below) {
            (Some(a), Some(b)) => Some(if a - standing <= standing - b { a } else { b }),
            (a, b) => a.or(b),
        }
    }

    /// Every support face in column `(x, z)`, ascending in `y`.
    pub fn supports_in_column(&self, x: i64, z: u32) -> Vec<u32> {
        let c = self.config;
        if z >= c.depth {
            return Vec::new();
        }
        match self.solid_column(x, z) {
            Some(m) => {
                let mut out = Vec::new();
                for j in 0..m.len() {
                    let mut s = support_word(m, j, c.height);
                    while s != 0 {
                        out.push(j as u32 * 128 + s.trailing_zeros());
                        s &= s - 1;
                    }
                }
                out
            }
            None => (0..c.height)
                .filter(|&y| self.is_support_direct(x, y, z))
                .collect(),
        }
    }

    /// Depth of the free water standing on the support face `(x, y, z)`, in metres, as
    /// the stores hold it: the fills of the void cells from `y + 1` up while each one
    /// holds water, summed and multiplied by `voxel_m`. Unrounded — a 0.3-full cell is
    /// 0.3 voxels of water — and zero when the cell directly above is dry, so a film
    /// running down a slope reads as the film it is.
    pub fn water_depth_m(&self, x: i64, y: u32, z: u32) -> f64 {
        let c = self.config;
        if z >= c.depth {
            return 0.0;
        }
        let mut depth = 0.0;
        for yy in y + 1..c.height {
            if self.material_at(x, yy, z).is_solid() {
                break;
            }
            let f = self.free_at(x, yy, z);
            if !(f > 0.0) {
                break;
            }
            depth += f;
        }
        depth * c.voxel_m
    }

    /// Depth of the **settled standing water** on the support face `(x, y, z)`, metres:
    /// water held up from below, and not water in transit
    /// (`design/handoffs/voxel-terrain-note-standing-depth-2026-09-22.md`).
    ///
    /// The same walk as [`VoxelView::water_depth_m`], with one more stop: a cell's water
    /// counts only while the cell **under** it is the face itself or at least
    /// [`Config::standing_support_fill`] full. A pool's cells sit 0.87–0.96 full with water on
    /// them and read whole; a shower's falling column (fills 0.11 / 0.25 / 0.37 … over a
    /// film) reads as its bottom cell and nothing above it, because a third-full cell is
    /// not holding up the water over it.
    ///
    /// A **reader over the fills, not solver state.** The solver has no per-cell
    /// "at rest" flag, so moving water that is deeper than half a cell — a full stream
    /// channel — reads as standing here, and the partial top cell of a pool sitting on a
    /// half-full cell counts. What it does refuse is the case the note measured: a falling
    /// column read as depth over a film.
    pub fn standing_depth_m(&self, x: i64, y: u32, z: u32) -> f64 {
        let c = self.config;
        if z >= c.depth {
            return 0.0;
        }
        let mut depth = 0.0;
        let mut below = 1.0;
        for yy in y + 1..c.height {
            if self.material_at(x, yy, z).is_solid() {
                break;
            }
            let f = self.free_at(x, yy, z);
            if !(f > 0.0) || below < c.standing_support_fill {
                break;
            }
            depth += f;
            below = f;
        }
        depth * c.voxel_m
    }

    /// How many contiguous [`Material::Soil`] voxels sit at `(x, y, z)` and below it,
    /// `y` included: one column's contiguous soil, and nothing else. Zero when
    /// `(x, y, z)` is itself not soil.
    ///
    /// It is **not** a plant's root box and says nothing about one (Astra R7.6). The
    /// flora layer collects the `Material::Soil` voxels of the whole box itself, per
    /// voxel and not contiguously (`crates/cubarium-voxel-flora/src/step.rs`'s
    /// `root_box`), so a stand on a rock face can have soil in reach beside or under it
    /// while this returns zero for its own column.
    pub fn soil_below(&self, x: i64, y: u32, z: u32) -> u32 {
        if z >= self.config.depth || y >= self.config.height {
            return 0;
        }
        let mut n = 0;
        for yy in (0..=y).rev() {
            if self.material_at(x, yy, z) != Material::Soil {
                break;
            }
            n += 1;
        }
        n
    }

    /// Pore water in one voxel, cubic metres: its fill times its material's pore
    /// capacity times the voxel volume. Zero in air and bedrock.
    pub fn pore_water_m3(&self, x: i64, y: u32, z: u32) -> f64 {
        let i = self.config.index(x, y, z);
        self.pore(i)
            * self.config.materials.pore_capacity(self.material[i])
            * self.config.voxel_volume()
    }

    /// Geometric sky visibility of the top face of `(x, y, z)`: the cosine-weighted
    /// fraction of a fixed 17-ray fan from the centre of that face that leaves the world
    /// without entering a solid.
    ///
    /// The fan is the zenith (weight 1), eight azimuths at 45-degree steps at 60 degrees
    /// of elevation (weight `sin 60`) and the same eight at 30 degrees (weight
    /// `sin 30`). A ray leaves the world at `y >= height` or, on a ring, at `z` outside
    /// `0..depth`; `x` wraps, so the strip never has a side to escape through. On a torus
    /// `z` wraps too and a ray leaves only through the top (WRAP-CORE, plan §2.4): it still
    /// ends, because every ray climbs. A torus marches by whole-cell offsets from the face
    /// (`floor(0.5 + d·t)` added to the face's own column), so a world rolled by whole cells
    /// in `x` and `z` sees exactly the same sky, bit for bit. Marching
    /// is by fixed sub-voxel steps of a quarter voxel, sampling the voxel each step
    /// lands in: cheap, and exactly symmetric under an `x` reflection because the
    /// azimuth set is closed under negating the `x` component.
    ///
    /// Pure geometry. Canopies are not here — a plant layer multiplies its own
    /// attenuation onto this.
    pub fn sky_visibility(&self, x: i64, y: u32, z: u32) -> f64 {
        let c = self.config;
        if z >= c.depth || y + 1 >= c.height {
            // Nothing above the top face of the topmost row to be blocked by, and
            // nothing to march through either: it is open sky.
            return if z < c.depth { 1.0 } else { 0.0 };
        }
        // The world's memo, for a column named on the ring (an unwrapped `x` marches from
        // another origin, so it is computed as asked).
        if let Some(memo) = self.sky_memo
            && (0..i64::from(c.width)).contains(&x)
            && let Some(slot) = memo.slot(self.terrain_version, c, c.index(x, y, z))
        {
            use std::sync::atomic::Ordering;
            let held = slot.load(Ordering::Relaxed);
            if held != SKY_EMPTY {
                return f64::from_bits(held);
            }
            let value = self.sky_visibility_direct(x, y, z);
            slot.store(value.to_bits(), Ordering::Relaxed);
            return value;
        }
        self.sky_visibility_direct(x, y, z)
    }

    /// **Whether any ray of face `(x, y, z)`'s [`VoxelView::sky_visibility`] fan samples one
    /// of `cells`** (`Config::index`, ascending), whose rows are `rows` (ascending, unique):
    /// when none does, every cell its rays read is as it was and its visibility has not
    /// changed (TERRAIN-EDITS: a reader holding a face's sky keeps it across an edit its rays
    /// never sample). Walks only each ray's samples on `rows`, never its whole march; a
    /// sample past where the march would have stopped counts too, so a `true` may be one a
    /// march would not need, a `false` never misses.
    pub fn sky_rays_touch(&self, x: i64, y: u32, z: u32, cells: &[u32], rows: &[u32]) -> bool {
        self.sky_rays_touch_in(x, y, z, cells, rows, None)
    }

    /// [`VoxelView::sky_rays_touch`] with the edits' footprint (`cone`'s boxes): a sample
    /// outside every box is no edited cell, skipped before the cell lookup.
    pub fn sky_rays_touch_in(&self, x: i64, y: u32, z: u32, cells: &[u32], rows: &[u32], cone: Option<&crate::edit_log::SkyCone>) -> bool {
        let c = self.config;
        if z >= c.depth || y + 1 >= c.height {
            return false;
        }
        const STEP: f64 = RAY_STEP;
        let torus = c.topology.wraps_z();
        let origin = (x as f64 + 0.5, (y + 1) as f64, z as f64 + 0.5);
        let first = rows.partition_point(|&r| r <= y);
        for &(dx, dy, dz, _) in RAY_FAN.iter() {
            for &r in &rows[first..] {
                // The samples `k ≥ 1` whose height `origin.1 + dy·STEP·k` falls in row `r`,
                // one wider either side against rounding (the row test below decides).
                let lo = ((f64::from(r) - origin.1) / (dy * STEP)).ceil().max(2.0) as u64 - 1;
                let hi = ((f64::from(r + 1) - origin.1) / (dy * STEP)).ceil() as u64 + 1;
                // The columns those samples can fall in: skip the row when none is under an
                // edit.
                if let Some(k) = cone {
                    let (t0, t1) = (STEP * lo as f64, STEP * hi as f64);
                    let (xa, xb) = (origin.0 + dx * t0, origin.0 + dx * t1);
                    let (za, zb) = (origin.2 + dz * t0, origin.2 + dz * t1);
                    // A torus samples by whole-cell offsets, which may round to the next cell
                    // where the sum above does not: one cell wider each way.
                    let pad = i64::from(torus);
                    if !k.footprint_meets(
                        xa.min(xb).floor() as i64 - pad,
                        xa.max(xb).floor() as i64 + pad,
                        za.min(zb).floor() as i64 - pad,
                        za.max(zb).floor() as i64 + pad,
                    ) {
                        continue;
                    }
                }
                for k in lo..hi.max(lo) {
                    let t = STEP * k as f64;
                    if torus {
                        let (sx, py, sz) = self.torus_sample((x, y, z), (dx, dy, dz), t);
                        if py.floor() as u32 != r || cone.is_some_and(|k| !k.footprint_holds(sx, sz)) {
                            continue;
                        }
                        if cells.binary_search(&(c.index(sx, r, sz) as u32)).is_ok() {
                            return true;
                        }
                        continue;
                    }
                    let (py, pz) = (origin.1 + dy * t, origin.2 + dz * t);
                    if pz < 0.0 || pz >= c.depth as f64 || py.floor() as u32 != r {
                        continue;
                    }
                    let (sx, sz) = ((origin.0 + dx * t).floor() as i64, pz.floor() as u32);
                    if cone.is_some_and(|k| !k.footprint_holds(sx, sz)) {
                        continue;
                    }
                    let i = c.index(sx, r, sz) as u32;
                    if cells.binary_search(&i).is_ok() {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// [`VoxelView::sky_visibility`] computed: the hemisphere of rays.
    fn sky_visibility_direct(&self, x: i64, y: u32, z: u32) -> f64 {
        let torus = self.config.topology.wraps_z();
        let paths = (torus && self.config.height <= SKY_PATH_ROWS).then(|| &*SKY_PATHS);
        let origin = (x as f64 + 0.5, (y + 1) as f64, z as f64 + 0.5);
        let mut total = 0.0;
        let mut open = 0.0;
        for (i, &(dx, dy, dz, weight)) in RAY_FAN.iter().enumerate() {
            total += weight;
            let escapes = if let Some(paths) = paths {
                self.sky_path_open(x, y + 1, z, &paths[i])
            } else if torus {
                self.ray_escapes_torus((x, y, z), (dx, dy, dz))
            } else {
                self.ray_escapes(origin, (dx, dy, dz))
            };
            if escapes {
                open += weight;
            }
        }
        open / total
    }

    fn sky_path_open(&self, x: i64, first_row: u32, z: u32, path: &[SkyOffset]) -> bool {
        let c = self.config;
        for &(dx, rise, dz) in path {
            let y = first_row + u32::from(rise);
            if y >= c.height {
                break;
            }
            let sx = wrap_x(x + i64::from(dx), c.width);
            let sz = wrap_x(i64::from(z) + i64::from(dz), c.depth);
            let cell = (y as usize * c.depth as usize + sz) * c.width as usize + sx;
            if self.material[cell].is_solid() {
                return false;
            }
        }
        true
    }

    /// The sample a torus ray of face `(x, y, z)` takes at `t` voxels along `dir`: its cell's
    /// `x` (unwrapped), its height in rows (float), and its `z` (wrapped). The column is the
    /// face's own plus a whole-cell offset, so rolling the world rolls every sample exactly.
    #[inline]
    fn torus_sample(&self, (x, y, z): (i64, u32, u32), dir: (f64, f64, f64), t: f64) -> (i64, f64, u32) {
        let ox = (0.5 + dir.0 * t).floor() as i64;
        let oz = (0.5 + dir.2 * t).floor() as i64;
        let py = f64::from(y + 1) + dir.1 * t;
        let wz = (i64::from(z) + oz).rem_euclid(i64::from(self.config.depth)) as u32;
        (x + ox, py, wz)
    }

    /// [`Self::ray_escapes`] on a torus: the ray wraps in `z` as in `x` and leaves only
    /// through the top.
    fn ray_escapes_torus(&self, face: (i64, u32, u32), dir: (f64, f64, f64)) -> bool {
        let c = self.config;
        const STEP: f64 = RAY_STEP;
        let limit = 8 * c.height as u64 + 8 * c.depth as u64 + 16;
        for k in 1..=limit {
            let (sx, py, sz) = self.torus_sample(face, dir, STEP * k as f64);
            if py >= c.height as f64 {
                return true;
            }
            if self.material_at(sx, py.floor() as u32, sz).is_solid() {
                return false;
            }
        }
        // Unreachable for a climbing ray; a blocked answer is the safe one.
        false
    }

    /// March one ray by quarter-voxel steps: `true` if it leaves the world, `false` if
    /// it enters a solid first. Every ray in the fan climbs, so `y` grows without bound
    /// and the walk always ends.
    fn ray_escapes(&self, origin: (f64, f64, f64), dir: (f64, f64, f64)) -> bool {
        let c = self.config;
        const STEP: f64 = RAY_STEP;
        let limit = 8 * c.height as u64 + 8 * c.depth as u64 + 16;
        for k in 1..=limit {
            let t = STEP * k as f64;
            let px = origin.0 + dir.0 * t;
            let py = origin.1 + dir.1 * t;
            let pz = origin.2 + dir.2 * t;
            if py >= c.height as f64 {
                return true;
            }
            if pz < 0.0 || pz >= c.depth as f64 {
                return true;
            }
            let (vy, vz) = (py.floor() as u32, pz.floor() as u32);
            if self.material_at(px.floor() as i64, vy, vz).is_solid() {
                return false;
            }
        }
        // Unreachable for a climbing ray; a blocked answer is the safe one.
        false
    }

    /// Total free plus pore plus aquifer water in cubic metres: the **in-world** stores,
    /// which is what [`Ledger::expected_stored`] explains. The atmosphere is not in here
    /// under either budget; [`VoxelView::total_water_m3`] adds it.
    pub fn stored_m3(&self) -> f64 {
        let v = self.config.voxel_volume();
        let mut total = self.aquifer_m3 + self.reservoir_m3;
        for (i, m) in self.material.iter().enumerate() {
            total += self.free[i] * v * if m.is_solid() { 0.0 } else { 1.0 };
        }
        if let Some(soil) = self.soil {
            total += soil.total_m3(&self.config.materials);
        }
        total
    }

    /// Every store the world owns: [`VoxelView::stored_m3`] plus the atmosphere (vapour and
    /// cloud).
    pub fn total_water_m3(&self) -> f64 {
        self.stored_m3() + self.atmosphere_m3 + self.cloud_m3
    }

    /// The in-world conservation residual, `stored - expected`. Zero to floating-point
    /// noise under either budget, and any term in it is a real leak.
    pub fn water_residual(&self) -> f64 {
        self.stored_m3() - self.ledger.expected_stored()
    }

    /// The atmosphere's own residual, `atmosphere - expected`. Zero under either budget:
    /// an open-budget world never deposits and never draws.
    pub fn atmosphere_residual(&self) -> f64 {
        self.atmosphere_m3 + self.cloud_m3 - self.ledger.expected_atmosphere()
    }

    /// The cloud store's own residual, `cloud - expected` (CORE-SEASON).
    pub fn cloud_residual(&self) -> f64 {
        self.cloud_m3 - self.ledger.expected_cloud()
    }

    /// The Core reservoir's own residual, `reservoir - expected` (CORE-SEASON).
    pub fn reservoir_residual(&self) -> f64 {
        self.reservoir_m3 - self.ledger.expected_reservoir()
    }

    /// Both residuals at once — the one number a closed-budget run asserts on. Not a sum
    /// of signed errors that could cancel: it is `total - expected_total`, and the two
    /// halves are checkable separately above.
    pub fn total_residual(&self) -> f64 {
        self.total_water_m3() - self.ledger.expected_total()
    }
}

/// The default worker count for `available` reported cores: all but one, and never
/// fewer than one.
///
/// Pure so the policy is testable without owning the machine's core count.
fn threads_for(available: usize) -> usize {
    available.saturating_sub(1).max(1)
}

/// The thread count the plain entry points ([`World::step`], the fauna crate's
/// `Fauna::step`) split their read-only phases across: **every core the OS reports but
/// one**, or one if it reports nothing.
///
/// Parallel is the default (Wrysk, 2026-09-18) and the board runs nothing else, so the
/// tick may have all of it bar a single core (Wrysk, 2026-09-21). That one is not spare
/// capacity: the frame the tick just produced still has to be recorded, submitted and
/// page-flipped, and a tick that owns every core starves the thread doing it.
/// `step_with(1)` is the serial run, and `cubarium-voxel-sim`'s `SimConfig::threads` is
/// the host's knob.
pub fn default_threads() -> usize {
    thread_override().unwrap_or_else(|| {
        threads_for(std::thread::available_parallelism().map_or(1, std::num::NonZero::get))
    })
}

/// `dst.copy_from_slice(src)`, cut into contiguous pieces across the process's water pool
/// of `threads` workers when there are enough bytes to pay for the hand-off (the
/// `parallel` feature); else on the calling thread. [`World::restore_water_from`]'s copy.
pub(crate) fn copy_dense<T: Copy + Send + Sync>(dst: &mut [T], src: &[T], threads: usize) {
    #[cfg(feature = "parallel")]
    if threads > 1 && std::mem::size_of_val(src) >= 1 << 20 {
        use rayon::prelude::*;
        let pool = cubarium_rules::water::host::pool(threads);
        let piece = src.len().div_ceil(threads * 2).max(1);
        pool.install(|| {
            dst.par_chunks_mut(piece)
                .zip(src.par_chunks(piece))
                .for_each(|(d, s)| d.copy_from_slice(s));
        });
        return;
    }
    let _ = threads;
    dst.copy_from_slice(src);
}

/// Set by [`set_thread_override`]; `0` is unset.
static THREAD_OVERRIDE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Pin the process's default thread count: [`default_threads`], and so [`World::step`],
/// `Fauna::step` and `cubarium-voxel-sim`'s `SimConfig::default()`, all return `threads`
/// from now on. `0` clears it. For a tool run many times side by side (the gate's
/// autopsies and censuses), so each run takes its share of the machine, not all of it
/// (`threads=` on those examples). Execution only, like every thread count here.
pub fn set_thread_override(threads: usize) {
    THREAD_OVERRIDE.store(threads, std::sync::atomic::Ordering::Relaxed);
}

/// The pinned thread count, if any: [`set_thread_override`]'s, else a positive
/// `CUBARIUM_THREADS` from the environment (read once), else `None`.
pub fn thread_override() -> Option<usize> {
    static ENV: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    match THREAD_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed) {
        0 => *ENV.get_or_init(|| {
            std::env::var("CUBARIUM_THREADS")
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|&n: &usize| n > 0)
        }),
        n => Some(n),
    }
}

/// The world. Stepped at [`crate::TICK_HZ`]; the local day clock can read wall time
/// unless supplied through [`World::set_wall_clock`].
///
/// **Not serde**: what a save holds is `crate::snapshot::State`, written by field name
/// (WORLD-SAVE). A field of state added here is added there too, with its default for older
/// saves; a cache is not.
#[derive(Clone, Debug, PartialEq)]
pub struct World {
    /// Saved beside the state as a named-field document (`crate::savedoc`), not in the
    /// state: a new knob is not a new state field.
    pub(crate) config: Config,
    /// Shared with read copies; only terrain writers detach the grid.
    pub(crate) material: std::sync::Arc<Vec<Material>>,
    /// Free water and its change journal ([`crate::water_journal::FreeWater`]): every write
    /// marks the tiles it changed.
    pub(crate) free: crate::water_journal::FreeWater,
    /// **The soil's pore water** (WATER-TABLE (b)): buckets per (column, soil run, layer),
    /// and the saturated zone the water table holds full by rule ([`crate::soil`]). State.
    pub(crate) soil: crate::soil::Soil,
    pub(crate) aquifer_m3: f64,
    /// The lumped atmosphere: water aloft, with no position in the world. Filled by
    /// evaporation, transpiration and the outlet's export under a closed budget
    /// ([`Config::closed_water_budget`]) and emptied by showers; always zero under the
    /// open budget. Route C will give the water in here a place to be; route B only
    /// counts it.
    pub(crate) atmosphere_m3: f64,
    /// **The cloud store** (CORE-SEASON, Wrysk 2026-10-19: "wouldnt normally that extra
    /// humidity become clouds"): water aloft past saturation, lumped like the vapour in
    /// `atmosphere_m3`. Condensed from it, evaporated back into it as the air warms, rained
    /// out by its thickness ([`crate::weather`]). Zero with the stage off.
    pub(crate) cloud_m3: f64,
    /// **The Core's reservoir** (CORE-SEASON): groundwater seeping in from the aquifer, which
    /// the Core's pump lifts to the spring ([`Config::core`], [`crate::water::reentry`]).
    /// Zero with no Core.
    pub(crate) reservoir_m3: f64,
    /// The weather: the day clock's sun, the temperature, the rain event now falling, the
    /// dry gap, fog, lightning and the counts ([`crate::weather`]). Drawn from the
    /// world's own seed, so the weather is a property of the world.
    pub(crate) weather: crate::weather::Weather,
    pub(crate) outlet_open: bool,
    pub(crate) tick: u64,
    /// Bumped by every material change a command actually commits. See
    /// [`VoxelView::terrain_version`].
    pub(crate) terrain_version: u64,
    pub(crate) ledger: Ledger,
    /// The one named outlet: when open it exports free water out of this cell.
    /// Generation picks the lowest void cell of the receiving basin.
    pub(crate) outlet_cell: Option<(u32, u32, u32)>,
    /// Where the aquifer discharges when its head rises above the cell. Generation
    /// picks a low void cell part way up the basin flank.
    pub(crate) spring_cell: Option<(u32, u32, u32)>,
    /// A lake's floor drain, joining it to the aquifer (see
    /// [`Config::lake_drain_m2_per_s`]): the void cells on the lake's floor, the
    /// conductance shared among them. Empty is no drain.
    pub(crate) lake_drain: Vec<(u32, u32, u32)>,
    /// The row a generator asks its lake filled to — the lake holds the rows below it —
    /// when no outlet marks it. Read once, by [`crate::hydrate::hydrate`].
    pub(crate) lake_datum_y: Option<u32>,
    /// **The surface water's face discharges** (PIPES, [`crate::water::PipeFlow`]): what the
    /// virtual pipes keep from substep to substep. State, saved (schema 27).
    pub(crate) pipe_flow: crate::water::PipeFlow,
    /// The spring's delivery so far this tick, m³ (PIPES: it is delivered every substep and
    /// read once, at the tick's end, as the stream's rate). Zero between ticks.
    pub(crate) spring_tick_m3: f64,
    /// **A cache, not state:** the void cells that hold free water — the active set the
    /// free-water phases iterate instead of the grid
    /// (`design/7_Research/voxel-tick-profile-2026-09-18.md`). Maintained by the store
    /// primitives that write the array; **not serialized**, so a decoded world rebuilds it
    /// on its first step, and equality is set equality. (The pore water's own sets went with
    /// the per-voxel pore store: the soil buckets keep their drainable runs themselves.)
    pub(crate) wet: crate::sparse::CellSet,
    /// **A cache, not state:** every column's void runs, derived from `material` alone.
    /// Rebuilt lazily when [`World::terrain_version`] moves and never otherwise. Not
    /// serialized, so a decoded world starts dirty. World-owned rather than thread-local:
    /// two worlds can share dimensions and a terrain version without sharing a floor plan
    /// (`design/handoffs/voxel-exchange-geometry-2026-09-18.md`).
    pub(crate) void_runs: VoidRuns,
    /// **A cache, not state:** every column's solid cells as bits, what the support-face
    /// lookup reads ([`SolidColumns`]). Not serialized: a decoded world rebuilds it with
    /// its active sets.
    pub(crate) solid: SolidColumns,
    /// **Training only, and not state:** how many ticks one water step stands for
    /// ([`World::set_water_every`]). `1` — what every world is built and decoded with — is
    /// the live tick: the water leg every tick at [`crate::DT`]. Not serialized, so no
    /// snapshot can carry the coarse mode into a live run: a run's cadence is one of its
    /// inputs (like its thread count), and a resume supplies it again.
    pub(crate) water_every: u32,
    /// **A cache, not state:** every cell's [`VoxelView::sky_visibility`] once computed,
    /// for the terrain version it was computed on ([`SkyMemo`]).
    pub(crate) sky_memo: SkyMemo,
    /// **A cache, not state:** the water exchange's working buffers, the world's own and
    /// freed with it ([`crate::water::ExchangeScratch`]). Not serialized; a clone starts
    /// without any.
    pub(crate) water_scratch: crate::water::ExchangeScratch,
    /// Sleep history for the next fall and exchange, and the current substep’s scratch.
    pub(crate) water_sleep: crate::water::SleepCache,
    /// **A cache, not state:** the cells the water table can seep into — void cells over
    /// permeable porous ground — in index order, for the terrain version they were read at
    /// ([`crate::water::SeepSites`]).
    pub(crate) seep_sites: crate::water::SeepSites,
    /// **A cache, not state:** the rows sealed raised lakes stand in, per column, for the
    /// terrain version and declarations they were read at ([`crate::raised::Seal`]).
    pub(crate) raised_seal: crate::raised::Seal,
    /// Recent material edits and their revisions, shared by incremental readers.
    /// A checkpoint retains the bounded ring for route and sky readers that lag behind it.
    pub(crate) solid_log: crate::edit_log::SolidLog,
    /// **A cache, not state** (GPU-WATER-D): while the GPU water backend runs the tick's rain,
    /// what the weather reserved for it ([`crate::water::gpu::SkyCapture`]); `None` otherwise.
    pub(crate) sky_capture: Option<crate::water::gpu::SkyCapture>,
}

/// The value of an empty [`SkyMemo`] slot: no visibility (a fraction of weights in
/// `0..=1`) has these bits.
const SKY_EMPTY: u64 = u64::MAX;
const SKY_SEGMENT_ROWS: usize = 16;

/// **A cache, not state**: each cell's terrain sky visibility, computed the first time a
/// reader asks for it and read from then on, until the terrain moves (SPEED-MATURE). The
/// hemisphere of rays is a function of `material` alone, so a slot holds exactly what the
/// direct call returns; a `terrain_version` the slots were not filled at empties them all
/// (once, under a lock) before any is read. Shared by every reader of the world through
/// its views — the plants' light and gates, the animals' `Light` receptor, the vines —
/// lock-free: a slot is one atomic word, and two readers racing to fill it store the same
/// value. A directory is allocated on first use; each 16-row column segment is
/// allocated only when queried. A clone or a decoded world starts empty.
pub(crate) struct SkyMemo {
    /// Runtime identity for terrain-derived caches held by readers of this world.
    id: u64,
    data: std::sync::Arc<SkyMemoData>,
    passage_revision: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

struct SkyMemoData {
    version: std::sync::atomic::AtomicU64,
    slots: std::sync::OnceLock<SkyPages>,
    reset: std::sync::Mutex<()>,
}

/// A directory of column segments. Only queried segments own atomic values.
struct SkyPages {
    plane: usize,
    cells: usize,
    /// The topology the slots were filled under (WRAP-CORE): a ring's sky is never read on a
    /// torus of the same shape.
    wrap_z: bool,
    segments: Box<[std::sync::OnceLock<Box<[std::sync::atomic::AtomicU64; SKY_SEGMENT_ROWS]>>]>,
}

impl SkyPages {
    fn address(&self, i: usize) -> (usize, usize) {
        let (col, y) = (i % self.plane, i / self.plane);
        ((y / SKY_SEGMENT_ROWS) * self.plane + col, y % SKY_SEGMENT_ROWS)
    }
}

impl Default for SkyMemo {
    fn default() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        SkyMemo {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            passage_revision: Default::default(),
            data: std::sync::Arc::new(SkyMemoData {
                version: std::sync::atomic::AtomicU64::new(u64::MAX),
                slots: std::sync::OnceLock::new(),
                reset: std::sync::Mutex::new(()),
            }),
        }
    }
}

impl Clone for SkyMemo {
    fn clone(&self) -> Self {
        let memo = SkyMemo::default();
        let revision = self.passage_revision.load(std::sync::atomic::Ordering::Relaxed);
        memo.passage_revision.store(revision, std::sync::atomic::Ordering::Relaxed);
        memo
    }
}

/// A cache compares equal whatever it holds: two worlds are the same world without it.
impl PartialEq for SkyMemo {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for SkyMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SkyMemo")
    }
}

impl SkyMemo {
    /// The world's runtime identity ([`VoxelView::terrain_cache_key`]).
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Share only after the lend has synchronized terrain. Keep the read world's
    /// runtime identity: its external terrain caches still belong to that world.
    pub(crate) fn share_from(&mut self, live: &Self) {
        self.data = live.data.clone();
        self.passage_revision = live.passage_revision.clone();
    }

    fn slot(&self, version: u64, config: &Config, i: usize) -> Option<&std::sync::atomic::AtomicU64> {
        self.data.slot(version, config, i)
    }

    pub(crate) fn follow(&mut self, config: &Config, old: u64, new: u64, edits: &[crate::edit_log::Edit]) {
        // A read copy may still query the previous terrain concurrently. Detach before
        // any invalidation, including a version mismatch that will clear lazily.
        std::sync::Arc::make_mut(&mut self.data).follow(config, old, new, edits);
    }
}

impl Clone for SkyMemoData {
    fn clone(&self) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        // Snapshot the version and slots together: the other reader may still be
        // performing its first lazy reset after the previous terrain edit.
        let _held = self.reset.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let slots = std::sync::OnceLock::new();
        if let Some(old) = self.slots.get() {
            let segments = old.segments.iter().map(|segment| {
                let copy = std::sync::OnceLock::new();
                if let Some(values) = segment.get() {
                    let _ = copy.set(Box::new(std::array::from_fn(|i| AtomicU64::new(values[i].load(Ordering::Relaxed)))));
                }
                copy
            }).collect();
            let _ = slots.set(SkyPages { plane: old.plane, cells: old.cells, wrap_z: old.wrap_z, segments });
        }
        Self {
            version: AtomicU64::new(self.version.load(Ordering::Acquire)),
            slots,
            reset: std::sync::Mutex::new(()),
        }
    }
}

impl SkyMemoData {
    /// Cell `i`'s slot for terrain `version` in a world of `cells`, emptied first if the
    /// slots were filled at another version.
    fn slot(&self, version: u64, config: &Config, i: usize) -> Option<&std::sync::atomic::AtomicU64> {
        use std::sync::atomic::{AtomicU64, Ordering};
        let cells = config.cells();
        if i >= cells {
            return None;
        }
        let plane = config.width as usize * config.depth as usize;
        let wrap_z = config.topology.wraps_z();
        let slots = self.slots.get_or_init(|| SkyPages {
            plane,
            cells,
            wrap_z,
            segments: (0..plane * (config.height as usize).div_ceil(SKY_SEGMENT_ROWS))
                .map(|_| std::sync::OnceLock::new()).collect(),
        });
        if slots.cells != cells || slots.plane != plane || slots.wrap_z != wrap_z {
            return None;
        }
        if self.version.load(Ordering::Acquire) != version {
            let _held = self
                .reset
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.version.load(Ordering::Acquire) != version {
                crate::voxel_reader!(SkyMemo, whole);
                for values in slots.segments.iter().filter_map(|segment| segment.get()) {
                    for s in values.iter() {
                        s.store(SKY_EMPTY, Ordering::Relaxed);
                    }
                }
                self.version.store(version, Ordering::Release);
            }
        }
        let (segment, row) = slots.address(i);
        let values = slots.segments[segment].get_or_init(|| {
            Box::new(std::array::from_fn(|_| AtomicU64::new(SKY_EMPTY)))
        });
        Some(&values[row])
    }
}

/// The share of the world's cells past which a batch's sky cone empties the whole memo
/// instead (a cost threshold, not a world number): a cone that big costs about what the
/// global clear does.
const SKY_LOCAL_SHARE: usize = 4;

impl SkyMemoData {
    /// **Bring the memo from terrain version `old` to `new` locally** (TERRAIN-EDITS): empty
    /// only the slots of the edits' sky cone ([`crate::edit_log::SkyCone`]) and keep every
    /// other. A memo not filled at `old` is left to its global clear on the next read, and so
    /// is a cone over a [`SKY_LOCAL_SHARE`]th of the world: an edit near the top of a tall
    /// open column, whose cone spreads over most of the ground below.
    pub(crate) fn follow(&mut self, config: &Config, old: u64, new: u64, edits: &[crate::edit_log::Edit]) {
        let n = config.cells();
        let Some(slots) = self.slots.get_mut() else {
            return;
        };
        if *self.version.get_mut() != old || slots.cells != n || slots.wrap_z != config.topology.wraps_z() {
            return;
        }
        #[cfg(feature = "profile")]
        if crate::profile::record_off() {
            return;
        }
        crate::voxel_reader!(SkyMemo);
        let cone = crate::edit_log::SkyCone::of(config, edits);
        if cone.volume() * SKY_LOCAL_SHARE > n {
            return;
        }
        cone.for_each(|x, y, z| {
            let (segment, row) = slots.address(config.index(i64::from(x), y, z));
            if let Some(values) = slots.segments[segment].get_mut() {
                *values[row].get_mut() = SKY_EMPTY;
            }
        });
        *self.version.get_mut() = new;
    }
}

/// Every column's **solid cells**, one bit per row (bit `y` of entry `z * width + x`):
/// the terrain half of the support-face test, so [`VoxelView::is_support`] is one load
/// and a shift and the step rule's nearest face one mask operation
/// (`design/handoffs/voxel-hot-path-geometry-2026-09-24.md`, item 3).
///
/// Terrain alone: water and plants never enter the test, so nothing but a material
/// change moves it. **A cache, not state**, derived from `material` and kept current by
/// every path that writes `material` once a world is built — `SetMaterial` sets its one
/// bit, `repair_isolated` its pockets', and [`World::rebuild_active_sets`] (the end of
/// construction, a snapshot's decode, a fixture's direct write) rebuilds it whole. A
/// clone copies it, which is right: a clone shares the terrain. Empty — and every reader
/// then takes the direct test — before a world's first rebuild (mid-generation). Each
/// column holds `ceil(height / 128)` words, including a partial last word.
#[derive(Clone, Debug, Default)]
pub(crate) struct SolidColumns {
    pub(crate) bits: Vec<u128>,
    /// DOOR-ROUTE: the same bits by [`Material::blocks`]`(true)` — each door cleared — for a
    /// reader that passes doors ([`VoxelView::doors_open`]). **Empty until the world holds a
    /// door** (then `bits` stands for it), so a door-free world keeps no second copy and pays
    /// one comparison per material write.
    pub(crate) open: Vec<u128>,
}

/// A cache compares equal to anything: `material`, which `World`'s equality compares,
/// is what it is derived from.
impl PartialEq for SolidColumns {
    fn eq(&self, _: &SolidColumns) -> bool {
        true
    }
}

impl SolidColumns {
    /// Rebuild from `material` whole.
    fn rebuild(&mut self, config: &Config, material: &[Material]) {
        self.bits.clear();
        self.open.clear();
        let plane = config.width as usize * config.depth as usize;
        let words = (config.height as usize).div_ceil(128);
        self.bits.resize(plane * words, 0);
        let mut doors = false;
        for (y, row) in material.chunks_exact(plane).enumerate() {
            for (col, m) in row.iter().enumerate() {
                if m.is_solid() {
                    self.bits[col * words + y / 128] |= 1u128 << (y % 128);
                }
                doors |= *m == Material::Door;
            }
        }
        if doors {
            self.open = self.bits.clone();
            for (y, row) in material.chunks_exact(plane).enumerate() {
                for (col, m) in row.iter().enumerate() {
                    if *m == Material::Door {
                        self.open[col * words + y / 128] &= !(1u128 << (y % 128));
                    }
                }
            }
        }
    }

    /// This cache made a copy of `other`'s (a lent copy following its live world).
    pub(crate) fn copy_from(&mut self, other: &SolidColumns) {
        self.bits.clone_from(&other.bits);
        self.open.clone_from(&other.open);
    }

    /// Record one cell's new material: `i` is its `Config::index`. Nothing to do while
    /// the cache is not built.
    pub(crate) fn set(&mut self, config: &Config, i: usize, material: Material) {
        if self.bits.is_empty() {
            return;
        }
        let plane = config.width as usize * config.depth as usize;
        let (col, y) = (i % plane, i / plane);
        let words = (config.height as usize).div_ceil(128);
        let col = col * words + y / 128;
        let bit = 1u128 << (y % 128);
        if material.is_solid() {
            self.bits[col] |= bit;
        } else {
            self.bits[col] &= !bit;
        }
        // DOOR-ROUTE: the door-open bits, from the first door on (until then they are `bits`).
        if self.open.is_empty() {
            if material != Material::Door {
                return;
            }
            self.open = self.bits.clone();
        }
        if material.blocks(true) {
            self.open[col] |= bit;
        } else {
            self.open[col] &= !bit;
        }
    }
}

/// Every column's **void runs**: the maximal stacks of non-solid cells, one entry per run.
/// Geometry only — a function of `material` and nothing else — so it is rebuilt exactly
/// when [`World::terrain_version`] moves: a `SetMaterial` that commits a change, or a
/// generation carve. Water, and which of the run's cells is wet, is **not** in here; the
/// exchange recomputes heads, `room_target`, drives, offers and acceptance every substep.
///
/// **A cache, not state**: not serialized, so a decoded world comes back dirty and the
/// next exchange builds it; a clone copies it, which is valid because a clone shares the
/// terrain. Since two worlds can share dimensions and a terrain version, it lives on the
/// `World` and not in the thread-local `SCRATCH`.
#[derive(Clone, Debug)]
pub(crate) struct VoidRuns {
    /// Per column `c`: the first index into [`Self::runs`] that belongs to column `c`.
    /// `plane + 1` entries, so column `c`'s runs are `runs[offset[c]..offset[c + 1]]`.
    /// Empty when dirty.
    pub(crate) offset: Vec<u32>,
    /// Every run, grouped by column in ascending `(col, y0)` order.
    pub(crate) runs: Vec<VoidRun>,
    /// One bit per non-solid row, in contiguous words per column.
    /// This is the same geometry as `runs`, in a form the water exchange can query
    /// without filling a dense per-cell displacement table every substep.
    pub(crate) mask: Vec<u128>,
    /// One bit per soil row, laid out as [`Self::mask`]: which retention depth a floor
    /// holds in the water exchange (WATER-FILM, `cubarium_rules::water::Params::retain`).
    pub(crate) soil: Vec<u128>,
    /// Per column: the lowest row of the run that is open to the sky — the run whose top
    /// is the world's top row — or `height` when the top cell itself is solid and the
    /// sky meets nothing it can wet. Rain and evaporation read it instead of walking every
    /// column down from the ceiling each tick; like the rest of this cache it moves only
    /// with the terrain.
    pub(crate) sky_floor: Vec<u32>,
    /// The `terrain_version` this cache was built from.
    version: u64,
    /// Set when the cache has never been built in this world, or after a decode.
    dirty: bool,
}

impl Default for VoidRuns {
    fn default() -> VoidRuns {
        VoidRuns {
            offset: Vec::new(),
            runs: Vec::new(),
            mask: Vec::new(),
            soil: Vec::new(),
            sky_floor: Vec::new(),
            version: 0,
            dirty: true,
        }
    }
}

/// The share of the plane's columns past which a batch rebuilds the void runs whole (a cost
/// threshold, not a world number).
const VOID_RUNS_LOCAL_SHARE: usize = 4;

/// Rows per [`VoidRuns::mask`] word; taller worlds use multiple words per column.
/// The panel's ring is 72 rows, so a 64-bit word was not enough.
pub(crate) const MASK_ROWS: usize = cubarium_rules::water::MASK_ROWS;

/// `len` set bits starting at row `y`: one run of rows in a column mask.
pub(crate) use cubarium_rules::water::run_bits;

/// One maximal stack of non-solid cells in one column: rows `y0..=top` inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VoidRun {
    pub(crate) y0: u32,
    pub(crate) top: u32,
}

/// Set equality, not layout equality: a **stale** cache carries no information, so it
/// equals anything — the same rule as [`crate::sparse::CellSet`], so a snapshot round trip
/// compares two worlds holding the same terrain whether or not either has built its cache.
impl PartialEq for VoidRuns {
    fn eq(&self, other: &VoidRuns) -> bool {
        self.dirty || other.dirty || self.runs == other.runs
    }
}

/// Ticks the convergence test looks back over.
pub const SETTLE_WINDOW: u32 = 100;

/// Ticks of no movement at all that count as rest. A world nothing is happening in should
/// not have to be stepped through the whole convergence window to say so.
pub const SETTLE_REST: u32 = 20;

/// Nothing has moved, at all, for the last [`SETTLE_REST`] samples.
fn at_rest(history: &[(f64, usize)]) -> bool {
    let n = SETTLE_REST as usize;
    if history.len() <= n {
        return false;
    }
    let last = history[history.len() - 1];
    history[history.len() - 1 - n..].iter().all(|&h| h == last)
}

/// Both readings have moved by less than their tolerance over the last `window` samples.
///
/// The pooled volume's is one per cent of itself. The wet-cell count's is one per cent of
/// **the pooled cell count**, with a floor of eight cells: a pool whose edge gains and
/// loses a film of a few cells as a shower falls on it is a settled pool, and on a world
/// with no water at all the floor is what stops an empty comparison deciding anything.
fn settled_over(history: &[(f64, usize)], window: usize) -> bool {
    if history.len() <= window {
        return false;
    }
    let (p0, c0) = history[history.len() - 1 - window];
    let (pooled, cells) = history[history.len() - 1];
    let volume_ok = (pooled - p0).abs() <= 0.01 * pooled.abs().max(p0.abs()).max(1e-12);
    let room = (0.01 * cells.max(c0) as f64).max(8.0);
    volume_ok && (cells as f64 - c0 as f64).abs() <= room
}

/// What [`World::settle`] measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settle {
    /// Ticks actually stepped.
    pub ticks: u32,
    /// Whether the pooled volume and the wet-cell count both stopped moving.
    pub converged: bool,
    /// Free water standing at the end, cubic metres.
    pub pooled_m3: f64,
    /// Void cells holding it.
    pub free_cells: usize,
    /// Pore water at the end, cubic metres.
    pub pore_m3: f64,
    /// Change in total stored water over the last [`SETTLE_WINDOW`] ticks: storage drift,
    /// which should be nothing at all in a world with no rain and no evaporation.
    pub drift_m3_per_100: f64,
    /// Settled **and** uninhabitable: water aloft and not one pool on the ground. A stable dry state is not a wet habitat (plan §4.4).
    pub dry_locked: bool,
}

impl World {
    /// Make the read-only snapshot used by an overlapped simulation tick.
    /// Unlike an independent clone, it belongs to this world's cache identity:
    /// its terrain and water initially agree exactly. Only `take_readable_from`
    /// may update it afterwards; never step or edit this snapshot independently.
    pub fn clone_for_read(&self) -> World {
        let mut copy = self.clone();
        copy.sky_memo.id = self.sky_memo.id;
        copy
    }

    /// Generate a world from its config. Deterministic in `config.seed`. Panics on a
    /// config [`Config::validate`] refuses.
    pub fn new(config: Config) -> World {
        World::new_reporting(config).0
    }

    /// [`World::new`], with what a terrarium build made ([`crate::terrarium::Report`]:
    /// its stream, halls and grove sites), for a seed gate that asks for them. `None`
    /// for the other generators.
    pub fn new_reporting(config: Config) -> (World, Option<crate::terrarium::Report>) {
        Self::build_terrain(config, true).expect("World::new needs a valid terrain config")
    }

    /// Generate terrain with every water store empty. Weather, soil buckets and
    /// active sets are ready, but neither initial stores nor hydration are applied.
    pub fn dry(config: Config) -> anyhow::Result<World> {
        Ok(Self::build_terrain(config, false)?.0)
    }

    /// Install an authoritative material grid in world order `(y * depth + z) * width + x`.
    /// Does not run a generator, charge stores, or hydrate the terrain.
    pub fn from_terrain(config: Config, materials: Vec<Material>) -> anyhow::Result<World> {
        config.validate()?;
        anyhow::ensure!(
            materials.len() == config.cells(),
            "terrain material count does not match dimensions"
        );
        let mut world = Self::allocate_terrain(config, materials);
        world.soil = crate::soil::Soil::build(&world.config, &world.material);
        crate::raised::validate_declarations(&mut world)?;
        world.weather = crate::weather::Weather::fresh(&world.config, 0, None);
        world.rebuild_active_sets();
        Ok(world)
    }

    pub(crate) fn allocate_terrain(config: Config, material: Vec<Material>) -> World {
        let n = config.cells();
        World {
            // Planned terrain owns its single dense material allocation.
            material: std::sync::Arc::new(material),
            free: vec![0.0; n].into(),
            soil: crate::soil::Soil::default(),
            aquifer_m3: 0.0,
            atmosphere_m3: 0.0,
            cloud_m3: 0.0,
            reservoir_m3: 0.0,
            weather: crate::weather::Weather::default(),
            outlet_open: false,
            tick: 0,
            water_every: 1,
            terrain_version: 0,
            ledger: Ledger::default(),
            outlet_cell: None,
            spring_cell: None,
            lake_drain: Vec::new(),
            lake_datum_y: None,
            pipe_flow: crate::water::PipeFlow::default(),
            spring_tick_m3: 0.0,
            sky_capture: None,
            wet: crate::sparse::CellSet::default(),
            void_runs: VoidRuns::default(),
            solid: SolidColumns::default(),
            sky_memo: SkyMemo::default(),
            water_scratch: crate::water::ExchangeScratch::default(),
            water_sleep: crate::water::SleepCache::default(),
            seep_sites: crate::water::SeepSites::default(),
            raised_seal: crate::raised::Seal::default(),
            solid_log: crate::edit_log::SolidLog::default(),
            config,
        }
    }

    fn build_terrain(
        config: Config,
        charge: bool,
    ) -> anyhow::Result<(World, Option<crate::terrarium::Report>)> {
        let _profile = crate::profile::founding::span("world_new");
        let mut stage = crate::profile::founding::span("allocate");
        config.validate()?;
        // A staged landscape states the weather that keeps its inventory moving, and it
        // states it before anything is built, so the config the world runs on — and the
        // config its snapshot carries — is the one the recipe asked for.
        let mut config = config;
        if let Some(water) = config.landform.water().copied() {
            water.cycle_into(&mut config);
        }
        let n = config.cells();
        let materials = if matches!(config.landform, crate::Landform::Planned(_)) {
            Vec::new()
        } else {
            vec![Material::Air; n]
        };
        let mut world = Self::allocate_terrain(config, materials);
        stage.next("landform");
        let report = crate::generate::landform(&mut world);
        stage.next("soil_build");
        // The soil buckets of the terrain the generator built, every layer empty.
        world.soil = crate::soil::Soil::build(&world.config, &world.material);
        drop(stage);
        if charge {
            world.charge_stores_and_hydrate()?;
        } else {
            crate::raised::validate_declarations(&mut world)?;
        }
        world.found_stores();
        Ok((world, report))
    }

    /// **Stage W's first step on dry terrain** (map editor plan §2): charge the aquifer and
    /// the atmosphere from the config, then `hydrate` the recipe's inventory into the
    /// geometry (which fills the declared raised lakes itself), and found the books, the
    /// weather and the active sets on the result. Exactly what [`World::new_reporting`]
    /// does after its generator: a generated world **is** [`World::dry`] followed by this.
    ///
    /// Refuses a world that holds any water, by name: `hydrate` is not idempotent (it adds
    /// to the aquifer), so a second call would double the inventory.
    pub fn charge_and_hydrate(&mut self) -> anyhow::Result<()> {
        let held = self.view().total_water_m3();
        anyhow::ensure!(
            held == 0.0,
            "charge_and_hydrate needs dry terrain, and this world holds {held:.6} m³ of water"
        );
        self.charge_stores_and_hydrate()?;
        self.found_stores();
        Ok(())
    }

    /// Charge and hydrate a world whose stores are all empty, leaving its books unfounded.
    fn charge_stores_and_hydrate(&mut self) -> anyhow::Result<()> {
        let _stage = crate::profile::founding::span("hydrate");
        self.aquifer_m3 = self
            .config
            .aquifer_volume_for_head(self.config.initial_aquifer_head_m);
        self.atmosphere_m3 = if self.config.closed_water_budget {
            self.config.initial_atmosphere_m3
        } else {
            0.0
        };
        crate::raised::validate_declarations(self)?;
        // A staged recipe's water inventory, poured into the geometry it just built. A
        // `Ridge` world and any recipe with no inventory are left exactly as they were.
        //
        // `hydrate` books what it adds, because it is safe to call on a world that already
        // holds water. This world does not: it was dry, so the inventory **is** what it
        // began with, and the booking is dropped in favour of recording it as the initial
        // stores ([`World::found_stores`]).
        if let Some(water) = self.config.landform.water().copied() {
            crate::hydrate::hydrate(self, &water);
            crate::raised::validate_declarations(self)?;
            self.ledger = Ledger::default();
        }
        Ok(())
    }

    /// Record the stores as the world's initial ones, and build its weather and active sets.
    fn found_stores(&mut self) {
        let mut stage = crate::profile::founding::span("ledger_and_weather");
        self.ledger.initial_stored = self.view().stored_m3();
        self.ledger.initial_atmosphere = self.atmosphere_m3;
        self.weather = crate::weather::Weather::fresh(&self.config, 0, None);
        // The active sets are built here rather than lazily so that a world is never in a
        // state where its cache disagrees with its arrays.
        stage.next("rebuild_active_sets");
        self.rebuild_active_sets();
    }

    /// A digest of where this world's water stands: free water per cell, the soil's pore
    /// water, the aquifer, reservoir, atmosphere and cloud stores, the outlet's state and
    /// the terrain version. Equal digests mean the same water on the same terrain; what a
    /// prepared-water revision is keyed by (map editor plan §2). One pass over the arrays.
    pub fn water_digest(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        (self.config.width, self.config.height, self.config.depth).hash(&mut h);
        self.terrain_version.hash(&mut h);
        self.outlet_open.hash(&mut h);
        for v in [self.aquifer_m3, self.reservoir_m3, self.atmosphere_m3, self.cloud_m3] {
            v.to_bits().hash(&mut h);
        }
        for (i, f) in self.free.iter().enumerate() {
            if *f != 0.0 {
                (i, f.to_bits()).hash(&mut h);
            }
        }
        self.soil.hash_water(&mut h);
        h.finish()
    }

    /// An all-air world over one bedrock floor row: the fixture builder for tests and
    /// hand-authored scenes. Charged to [`Config::initial_aquifer_head_m`] like any
    /// other world. Panics on a config [`Config::validate`] refuses.
    pub fn empty(config: Config) -> World {
        config
            .validate()
            .expect("World::empty needs a valid Config");
        let n = config.cells();
        let mut material = vec![Material::Air; n];
        for x in 0..config.width as i64 {
            for z in 0..config.depth {
                material[config.index(x, 0, z)] = Material::Bedrock;
            }
        }
        let soil = crate::soil::Soil::build(&config, &material);
        let mut world = World {
            free: vec![0.0; n].into(),
            soil,
            aquifer_m3: 0.0,
            atmosphere_m3: 0.0,
            cloud_m3: 0.0,
            reservoir_m3: 0.0,
            weather: crate::weather::Weather::default(),
            outlet_open: false,
            tick: 0,
            water_every: 1,
            terrain_version: 0,
            ledger: Ledger::default(),
            outlet_cell: None,
            spring_cell: None,
            lake_drain: Vec::new(),
            lake_datum_y: None,
            pipe_flow: crate::water::PipeFlow::default(),
            spring_tick_m3: 0.0,
            sky_capture: None,
            wet: crate::sparse::CellSet::default(),
            void_runs: VoidRuns::default(),
            solid: SolidColumns::default(),
            sky_memo: SkyMemo::default(),
            water_scratch: crate::water::ExchangeScratch::default(),
            water_sleep: crate::water::SleepCache::default(),
            seep_sites: crate::water::SeepSites::default(),
            raised_seal: crate::raised::Seal::default(),
            solid_log: crate::edit_log::SolidLog::default(),
            material: std::sync::Arc::new(material),
            config,
        };
        world.aquifer_m3 = world
            .config
            .aquifer_volume_for_head(world.config.initial_aquifer_head_m);
        world.atmosphere_m3 = if world.config.closed_water_budget {
            world.config.initial_atmosphere_m3
        } else {
            0.0
        };
        world.ledger.initial_stored = world.view().stored_m3();
        world.ledger.initial_atmosphere = world.atmosphere_m3;
        world.weather = crate::weather::Weather::fresh(&world.config, 0, None);
        crate::raised::validate_declarations(&mut world)
            .expect("World::empty needs valid raised lakes on its bedrock floor");
        world.rebuild_active_sets();
        world
    }

    /// The world a save holds ([`crate::snapshot`]): its state and its config, with every
    /// cache empty (the water active sets are built by the decoder after validation).
    pub(crate) fn from_state(config: Config, s: crate::snapshot::State) -> World {
        let sky_memo = SkyMemo::default();
        sky_memo.passage_revision.store(s.terrain_log.version(), std::sync::atomic::Ordering::Relaxed);
        World {
            config,
            material: std::sync::Arc::new(s.material),
            free: s.free.into(),
            soil: s.soil,
            aquifer_m3: s.aquifer_m3,
            atmosphere_m3: s.atmosphere_m3,
            cloud_m3: s.cloud_m3,
            reservoir_m3: s.reservoir_m3,
            weather: s.weather,
            outlet_open: s.outlet_open,
            tick: s.tick,
            terrain_version: s.terrain_version,
            ledger: s.ledger,
            outlet_cell: s.outlet_cell,
            spring_cell: s.spring_cell,
            lake_drain: s.lake_drain,
            lake_datum_y: s.lake_datum_y,
            pipe_flow: s.pipe_flow,
            spring_tick_m3: 0.0,
            wet: crate::sparse::CellSet::default(),
            void_runs: VoidRuns::default(),
            solid: SolidColumns::default(),
            water_every: 1,
            sky_memo,
            water_scratch: crate::water::ExchangeScratch::default(),
            water_sleep: crate::water::SleepCache::default(),
            seep_sites: crate::water::SeepSites::default(),
            raised_seal: crate::raised::Seal::default(),
            solid_log: s.terrain_log,
            sky_capture: None,
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Re-key the draws that read `config.seed` (the weather's, and the plant and animal
    /// layers' keyed draws) from now on, leaving terrain and state as they are: a study's
    /// replicate of one saved world under other weather and draws.
    pub fn reseed(&mut self, seed: u64) {
        self.config.seed = seed;
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// How many material changes this world has committed. See
    /// [`VoxelView::terrain_version`].
    pub fn terrain_version(&self) -> u64 {
        self.terrain_version
    }

    /// How many solidity flips this world has committed. See
    /// [`VoxelView::solid_version`].
    pub fn solid_version(&self) -> u64 {
        self.solid_log.version()
    }

    /// The world's terrain change record ([`crate::edit_log`]).
    pub fn solid_log(&self) -> &crate::edit_log::TerrainLog {
        &self.solid_log
    }

    /// The world's terrain change record ([`crate::edit_log`]); [`World::solid_log`].
    pub fn terrain_log(&self) -> &crate::edit_log::TerrainLog {
        &self.solid_log
    }

    /// The material diffs after terrain version `v` ([`VoxelView::terrain_changes_since`]).
    pub fn terrain_changes_since(&self, v: u64) -> Option<impl Iterator<Item = crate::edit_log::Edit> + '_> {
        self.solid_log.edits_since(v, self.terrain_version)
    }

    /// The free water's change journal ([`crate::water_journal`]).
    pub fn free_water_journal(&self) -> &crate::water_journal::WaterJournal {
        self.free.journal()
    }

    /// The pore water's change journal ([`crate::water_journal`]).
    pub fn soil_water_journal(&self) -> &crate::water_journal::WaterJournal {
        self.soil.journal()
    }

    /// [`VoxelView::free_water_key`].
    pub fn free_water_key(&self) -> (u64, u64) {
        self.free.journal().key()
    }

    /// [`VoxelView::free_water_changes_since`].
    pub fn free_water_changes_since(&self, since: (u64, u64)) -> Option<crate::water_journal::TileChanges> {
        self.free.journal().changes_since(since)
    }

    /// [`VoxelView::soil_water_key`].
    pub fn soil_water_key(&self) -> (u64, u64) {
        self.soil.journal().key()
    }

    /// [`VoxelView::soil_water_changes_since`].
    pub fn soil_water_changes_since(&self, since: (u64, u64)) -> Option<crate::water_journal::TileChanges> {
        self.soil.journal().changes_since(since)
    }

    /// The named outlet cell, if the world has one.
    pub fn outlet_cell(&self) -> Option<(u32, u32, u32)> {
        self.outlet_cell
    }

    /// Name a different outlet cell, or `None` for no outlet.
    pub fn set_outlet_cell(&mut self, cell: Option<(u32, u32, u32)>) {
        self.outlet_cell = cell;
    }

    /// Whether the outlet is currently exporting.
    pub fn outlet_open(&self) -> bool {
        self.outlet_open
    }

    /// **Declare a raised lake** (RAISED-LAKES, [`crate::raised`]): a lake standing above the
    /// water table at its own level, which the founding fills ([`crate::hydrate::hydrate`]) and
    /// the live world keeps (its bed sealed, if asked; its own feed, if any). A generator calls
    /// it once its terrain is installed and before the world is hydrated, as it names its
    /// spring and its lake's datum. The declared level is cut to the bowl's spill and stored
    /// so; what the lake covers now is returned. Refused for a cell outside the world or in
    /// rock, a level at or under the bowl's floor, a lake that would outgrow four layers of the
    /// world (low ground with no spill under its level, not a raised lake), a floor below
    /// the shared water table, or a negative or nonfinite feed.
    pub fn declare_raised_lake(&mut self, lake: crate::raised::RaisedLake) -> anyhow::Result<crate::raised::Extent> {
        let e = crate::raised::checked_extent(self, &lake)?;
        self.config.raised_lakes.push(crate::raised::RaisedLake { level_y: e.level_y, ..lake });
        Ok(e)
    }

    /// The cell the aquifer discharges into, if the world has one.
    /// The lake's floor drain: the cells on its floor, empty if the world has none.
    pub fn lake_drain(&self) -> &[(u32, u32, u32)] {
        &self.lake_drain
    }

    /// The row the lake stands in the rows below (its datum; the planned maps and map files),
    /// if the world names one: its wet-season surface is `datum · voxel_m`.
    pub fn lake_datum_y(&self) -> Option<u32> {
        self.lake_datum_y
    }

    pub fn spring_cell(&self) -> Option<(u32, u32, u32)> {
        self.spring_cell
    }

    /// Name a different spring cell, or `None` for no spring.
    pub fn set_spring_cell(&mut self, cell: Option<(u32, u32, u32)>) {
        self.spring_cell = cell;
    }

    /// Aquifer head in metres above `y = 0`.
    /// The lumped atmosphere store in cubic metres.
    pub fn atmosphere_m3(&self) -> f64 {
        self.atmosphere_m3
    }

    /// The cloud store in cubic metres (CORE-SEASON).
    pub fn cloud_m3(&self) -> f64 {
        self.cloud_m3
    }

    /// The Core's reservoir in cubic metres (CORE-SEASON).
    pub fn reservoir_m3(&self) -> f64 {
        self.reservoir_m3
    }

    pub fn aquifer_head_m(&self) -> f64 {
        self.config.aquifer_head_m(self.aquifer_m3)
    }

    pub fn view(&self) -> VoxelView<'_> {
        VoxelView {
            config: &self.config,
            material: &self.material,
            free: &self.free,
            soil: Some(&self.soil),
            tick: self.tick,
            terrain_version: self.terrain_version,
            solid_version: self.solid_log.version(),
            ledger: &self.ledger,
            aquifer_m3: self.aquifer_m3,
            atmosphere_m3: self.atmosphere_m3,
            cloud_m3: self.cloud_m3,
            reservoir_m3: self.reservoir_m3,
            outlet_open: self.outlet_open,
            outlet: self.outlet_cell,
            spring: self.spring_cell,
            weather: crate::weather::view(self),
            solid: &self.solid.bits,
            open: &self.solid.open,
            passes_doors: false,
            wet: (!self.wet.needs_rebuild(self.free.len())).then_some(&self.wet),
            sky_memo: Some(&self.sky_memo),
            solid_log: Some(&self.solid_log),
            free_journal: Some(self.free.journal()),
        }
    }

    /// Advance one tick: weather and rain, evaporation, infiltrate/fall/exchange substeps,
    /// drainage, the water table, spring discharge and the outlet, then the tick counter.
    /// Exchange and the later water phases run only when [`World::water_due`]; the others
    /// run every tick. [`World::step_with`] takes a thread count explicitly.
    pub fn step(&mut self) {
        self.step_with(default_threads());
    }

    /// [`World::step`] with a thread count. Execution only: it sizes the rayon pool the
    /// water phases split their columns across (`crate::water::exchange`), and `1` runs
    /// every phase on the calling thread.
    pub fn step_with(&mut self, threads: usize) {
        crate::water::step(self, threads);
        self.advance_tick();
    }

    /// Step until the water has stopped moving, or until `cap_ticks`, and say which.
    ///
    /// **Settling is measured, not assumed** (`design/terrain-generation-plan-2026-09-21.md`
    /// §4.4). A fresh world's pools are placed by geometry and its pore water by a
    /// retention rule; the solver then redistributes both, and how long that takes is a
    /// property of the landscape, not a constant anybody can write down. Convergence is
    /// the pooled volume and the wet-cell count each changing by under one per cent
    /// across the last [`SETTLE_WINDOW`] ticks.
    ///
    /// Nothing here is a claim about the water **cycle**: a world can be hydrostatically
    /// settled and still locked dry, which is what [`Settle::dry_locked`] reports.
    ///
    /// A world with a **stream running** through it settles on the same terms and the test
    /// is still the right one: river re-entry ([`crate::water::reentry`]) moves water from
    /// the sky to the spring and the outlet sends it back, so at steady state the *stored*
    /// volume and the wet-cell count are both constant while the water itself never stops
    /// moving. Flow-through converges here; only accumulation and drainage do not. And a
    /// ring with a stream in it is not dry-locked whatever its sky holds, because
    /// `dry_locked` asks for **no pool at all** and the stream makes one.
    ///
    /// `watch` is called with the world after every tick this steps, for a caller that
    /// has to see the water on its way to rest (the habitat's startup pre-roll remembers
    /// the deepest water every face saw).
    pub fn settle_watching(&mut self, cap_ticks: u32, mut watch: impl FnMut(&World)) -> Settle {
        self.settle_while(cap_ticks, |w| {
            watch(w);
            true
        })
    }

    /// [`World::settle_watching`], where the watcher also says whether to go on: `false`
    /// stops the settle after that tick, reported as not converged. A watcher that always
    /// says `true` is exactly [`World::settle_watching`]. What a founding that can be
    /// cancelled steps through.
    pub fn settle_while(
        &mut self,
        cap_ticks: u32,
        mut watch: impl FnMut(&World) -> bool,
    ) -> Settle {
        let window = SETTLE_WINDOW as usize;
        let mut history: Vec<(f64, usize)> = Vec::with_capacity(window + 1);
        let mut stored: Vec<f64> = Vec::with_capacity(window + 1);
        let mut ticks = 0;
        let mut converged;
        loop {
            let pooled = self.pooled_m3();
            let cells = self.wet_cells();
            history.push((pooled, cells));
            stored.push(self.view().stored_m3());
            converged = at_rest(&history) || settled_over(&history, window);
            if converged || ticks >= cap_ticks {
                break;
            }
            self.step();
            ticks += 1;
            if !watch(self) {
                converged = false;
                break;
            }
        }
        let pooled_m3 = history.last().map(|h| h.0).unwrap_or(0.0);
        let drift = if stored.len() > window {
            stored[stored.len() - 1] - stored[stored.len() - 1 - window]
        } else {
            stored.last().copied().unwrap_or(0.0) - stored.first().copied().unwrap_or(0.0)
        };
        Settle {
            ticks,
            converged,
            pooled_m3,
            free_cells: history.last().map(|h| h.1).unwrap_or(0),
            pore_m3: self.pore_m3(),
            drift_m3_per_100: drift,
            dry_locked: pooled_m3 <= 0.0 && self.atmosphere_m3 > 0.0,
        }
    }

    /// Bytes of working buffer the water exchange holds for this world (capacity). The
    /// buffers are the world's own: built on its first exchange, freed when it drops, and
    /// not copied by a clone.
    pub fn water_scratch_bytes(&self) -> usize {
        self.water_scratch.bytes()
    }

    /// The sleeping water columns' running totals since this world's sleep state was built
    /// (SLEEPING-WATER): wet-column substeps checked, how many of them slept, wakes and sleeps.
    /// A diagnostic; a decoded world starts from zero, a clone from its original's.
    pub fn water_sleep_stats(&self) -> cubarium_rules::water::sleep::SleepStats {
        self.water_sleep.state.stats
    }

    /// The virtual pipes' face discharges, m²/s (PIPES): per column, across its face to the
    /// `+x` neighbour and to the `+z` one, and each column's sky-open floor row (`height`:
    /// none). Empty before the first exchange. A diagnostic for probes.
    pub fn pipe_faces(&self) -> (&[f64], &[f64], &[u32]) {
        (&self.pipe_flow.x, &self.pipe_flow.z, &self.void_runs.sky_floor)
    }

    /// Whether column `col`'s water is asleep (SLEEPING-WATER). A diagnostic.
    pub fn water_column_asleep(&self, col: usize) -> bool {
        self.water_sleep.state.is_asleep(col)
    }

    /// A hash of the terrain alone: every cell's material, in index order, with the
    /// world's dimensions. Two worlds with the same terrain hash the same whatever their
    /// water, weather or tick; what a founding that must keep the picked terrain checks.
    pub fn terrain_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        (self.config.width, self.config.height, self.config.depth).hash(&mut h);
        for m in self.material.iter() {
            (*m as u8).hash(&mut h);
        }
        h.finish()
    }

    /// Step until the water has stopped moving, or until `cap_ticks`: see
    /// [`World::settle_watching`] for the rule, which this is with nobody watching.
    pub fn settle(&mut self, cap_ticks: u32) -> Settle {
        self.settle_watching(cap_ticks, |_| {})
    }

    /// Free water standing in the world, cubic metres.
    pub fn pooled_m3(&self) -> f64 {
        self.free.iter().sum::<f64>() * self.config.voxel_volume()
    }

    /// Pore water held in soil and rock, cubic metres.
    pub fn pore_m3(&self) -> f64 {
        self.soil.total_m3(&self.config.materials)
    }

    /// Void cells holding free water.
    pub fn wet_cells(&self) -> usize {
        self.free.iter().filter(|&&f| f > 0.0).count()
    }

    /// Move the tick counter on, after every phase that reads it has run.
    ///
    /// Split out of [`World::step`] for `cubarium-voxel-sim`, whose schedule runs the
    /// water phases one at a time and needs somewhere to put this. Never a rule: it is
    /// the clock, and it moves exactly once per tick either way.
    pub fn advance_tick(&mut self) {
        self.tick += 1;
    }

    /// **Coarse water** (`design/handoffs/voxel-live-world-training-2026-09-24.md`,
    /// "Fast water"): the lateral and groundwater phases — the exchange, drainage, the
    /// water table, the spring and the outlet — run on one tick in `every`, as one step of
    /// `every` ticks' worth at the same per-second rates, while the vertical phases — rain,
    /// evaporation, infiltration and fall — still run every tick. `1` is the live tick and
    /// the value a world is built or decoded with; the host may override it from its
    /// config. The exchange relaxes once per coarse step, so free water spreads sideways
    /// `every` times slower in simulated time.
    ///
    /// Honoured by [`World::step_with`] and by `cubarium-voxel-sim`'s schedule.
    pub fn set_water_every(&mut self, every: u32) {
        self.water_every = every.max(1);
    }

    /// Set the sleeping water columns' knobs (`Config::water_sleep`, SLEEPING-WATER) on a
    /// built world, and wake every column. A numerics switch like the others: what a paired
    /// probe or a side-by-side capture flips on one of two clones.
    pub fn set_water_sleep(&mut self, sleep: crate::WaterSleep) {
        self.config.water_sleep = sleep;
        self.water_sleep.state.reset();
    }

    /// Whether [`World::set_loaded_knob`] admits the world knob `name` (`world.<field>...`):
    /// the fields read by the running water solver, and climate knobs read afresh at each use
    /// (`climate.dry_season_rain`). A knob with retired defaults
    /// ([`crate::registry::Row::retired`]) must be one of these, so that a save loading at
    /// its new default is a change a loaded world can take (the load builds the solver's
    /// sleep cache afresh, as [`World::set_loaded_knob`] resets it).
    pub fn loaded_knob_admitted(name: &str) -> bool {
        matches!(
            name.split('.').nth(1),
            Some("water_sleep" | "pipes" | "water_substeps" | "slow_water_every"
                | "free_transfer_cap" | "free_flow_deadband" | "film_retention_rock_m"
                | "film_retention_soil_m" | "film_hold_m" | "standing_support_fill"
                | "rain_m_per_s" | "evaporation_m_per_s" | "outlet_m3_per_s"
                | "outlet_weir_per_tick" | "spring_k_m2_per_s" | "reentry_m3_per_s"
                | "reentry_floor_head_m" | "lake_drain_m2_per_s" | "core")
        ) || matches!(
            name,
            // WEATHER-TIMING: the dry season's rain multiplier, read afresh at every rain
            // draw (no state built from it), so a save holding the old default 1 follows 0.3.
            "world.climate.dry_season_rain"
                // VINE-SLOPE: the soil's holding angle, read afresh at every eligibility
                // check; the plants' kept slope verdicts carry the angle they were read at.
                | "world.soil_hold_deg"
                | "world.materials.timber_wall.pore_capacity"
                | "world.materials.timber_wall.permeability_per_s"
                | "world.materials.timber_wall.field_capacity"
                | "world.materials.timber_wall.wilting_point"
        )
    }

    /// Change a registered parameter on a loaded world. Only fields read by the running
    /// water solver are admitted here. Geometry, soil layout, stores, and weather state
    /// were built under the saved config and would need their own replacement procedure.
    pub fn set_loaded_knob(
        &mut self,
        name: &str,
        value: crate::registry::toml::Value,
    ) -> Result<(crate::registry::toml::Value, crate::registry::toml::Value), String> {
        let registry = crate::registry::world();
        if registry.row_for(name).is_none() {
            return Err(format!("unknown parameter `{name}`"));
        }
        if !World::loaded_knob_admitted(name) {
            return Err(format!("`{name}` cannot be changed on a loaded world"));
        }
        let mut config = self.config.clone();
        // These immutable fields can be any u64. TOML only represents signed integers.
        config.seed = 0;
        config.noise_seed = 0;
        let old = registry.get(&config, name)?;
        registry.set(&mut config, name, value).map_err(|e| format!("`{name}`: {e}"))?;
        let new = registry.get(&config, name)?;
        config.seed = self.config.seed;
        config.noise_seed = self.config.noise_seed;
        if config.materials.timber_wall != self.config.materials.timber_wall {
            config.validate().map_err(|e| e.to_string())?;
            let mut soil = self.soil.clone();
            soil.retune_timber(&self.config, &config, &self.material).map_err(|e| e.to_string())?;
            self.soil = soil;
        }
        self.config = config;
        if name.starts_with("world.materials.timber_wall.") {
            self.rebuild_active_sets();
        }
        self.water_sleep.state.reset();
        Ok((old, new))
    }

    /// GPU-WATER-D: which backend steps the water's substeps (`Config::water_backend`) on a
    /// built world. A numerics switch like the sleep's: the state is the same either way.
    pub fn set_water_backend(&mut self, backend: crate::WaterBackend) {
        self.config.water_backend = backend;
        self.water_sleep.state.reset();
    }

    /// Set the exchange's deadband (`Config::free_flow_deadband`, SLEEPING-WATER-R2) on a
    /// built world, and wake every water column. A numerics switch: what a paired probe
    /// flips on one of two clones.
    pub fn set_free_flow_deadband(&mut self, cells: f64) {
        self.config.free_flow_deadband = cells;
        self.water_sleep.state.reset();
    }

    /// How many ticks one water step stands for: `1` except in a training world.
    pub fn water_every(&self) -> u32 {
        self.water_every
    }

    /// Whether this tick runs the coarse water phases: every tick in a live world, one in
    /// [`World::water_every`] in a training one.
    pub fn water_due(&self) -> bool {
        self.water_every <= 1 || self.tick.is_multiple_of(u64::from(self.water_every))
    }

    /// Whether this tick runs the slow water phases — drainage and the water table
    /// ([`Config::slow_water_every`]): a water step ([`World::water_due`]) that is
    /// one in `slow_water_every` of them, on its own phase ([`crate::cadence::SLOW_WATER`]).
    /// Every water step when the knob is 1.
    pub fn slow_water_due(&self) -> bool {
        let every = u64::from(self.config.slow_water_every.max(1));
        let step = self.tick / u64::from(self.water_every.max(1));
        self.water_due() && crate::cadence::on_phase(step, every, crate::cadence::SLOW_WATER)
    }

    /// How many water steps one run of the slow water phases covers
    /// ([`Config::slow_water_every`], at least 1).
    pub fn slow_water_steps(&self) -> u32 {
        self.config.slow_water_every.max(1)
    }

    /// The seconds one coarse water step covers: [`crate::DT`] exactly in a live world.
    pub fn water_dt(&self) -> f64 {
        if self.water_every <= 1 {
            crate::DT
        } else {
            crate::DT * f64::from(self.water_every)
        }
    }

    /// Apply a command now — immediately, including while a frontend has the world
    /// paused; nothing is queued. Returns the signed volume in cubic metres actually
    /// accepted, zero for a non-water command or a refused amount. See
    /// [`crate::water::apply`] for the whole receipt contract.
    pub fn apply(&mut self, command: Command) -> f64 {
        crate::water::apply(self, command)
    }

    /// **A dig or build order, committed as one batch** (TERRAIN-EDITS, [`crate::edit_log`]):
    /// each cell written in the order given, exactly as [`Command::SetMaterial`] writes one
    /// (its water carried, displaced or booked the same way; an out-of-range cell skipped),
    /// then **one** entry in the terrain change record for the cells whose material changed —
    /// one terrain version, and one solid version if any of them turned solid or void — and
    /// the world's own terrain caches brought along locally (the sky memo's cone, the void
    /// runs' columns). A batch that changes nothing moves no version.
    pub fn apply_batch(&mut self, edits: &[CellEdit]) -> Committed {
        self.apply_batch_logged(edits).0
    }

    /// [`World::apply_batch`], with the cells it committed: each changed cell once, its
    /// material before the batch's first write and after its last, in cell order (map editor
    /// checkpoint 3: a brush step's undo record and the life it touched).
    pub fn apply_batch_logged(&mut self, edits: &[CellEdit]) -> (Committed, Vec<crate::CellChange>) {
        crate::voxel_reader!(Apply);
        let mut touched: Vec<(u32, Material)> = Vec::with_capacity(edits.len());
        for e in edits {
            if e.y >= self.config.height || e.z >= self.config.depth {
                continue;
            }
            let i = self.config.index(e.x, e.y, e.z);
            touched.push((i as u32, self.material[i]));
            crate::water::set_material(self, i, e.material);
        }
        // Each cell once: its material before the first write and after the last.
        touched.sort_by_key(|&(i, _)| i);
        touched.dedup_by_key(|&mut (i, _)| i);
        let mut log: Vec<crate::edit_log::Edit> = touched
            .into_iter()
            .filter(|&(i, was)| self.material[i as usize] != was)
            .map(|(cell, was)| crate::edit_log::Edit { cell, was, now: self.material[cell as usize], version: 0 })
            .collect();
        let changes = log.iter().map(|e| crate::CellChange { cell: e.cell, was: e.was, now: e.now }).collect();
        (self.commit_terrain(&mut log), changes)
    }

    /// Commit `edits` (each cell once, already written into `material`) as one batch of the
    /// terrain change record, and bring the world's terrain caches along: the one path every
    /// terrain write ends in ([`World::apply_batch`], [`crate::generate::repair_isolated`]).
    pub(crate) fn commit_terrain(&mut self, edits: &mut [crate::edit_log::Edit]) -> Committed {
        let flips = edits.iter().filter(|e| e.flips()).count();
        // A solid-to-solid soil change alters a floor's retention and roughness without a
        // solidity flip, which is all the sleeping water's own wake reads (WATER-FILM).
        for e in edits.iter() {
            if !e.flips() && (e.was == Material::Soil) != (e.now == Material::Soil) {
                crate::water::wake_column(self, e.cell as usize);
            }
        }
        if !edits.is_empty() {
            let old = self.terrain_version;
            self.terrain_version += 1;
            if self.solid_log.commit(&self.config, self.terrain_version, edits) {
                self.sky_memo.passage_revision.store(self.solid_version(), std::sync::atomic::Ordering::Relaxed);
            }
            self.sky_memo.follow(&self.config, old, self.terrain_version, edits);
        }
        Committed {
            changed: edits.len(),
            flips,
            terrain_version: self.terrain_version,
            solid_version: self.solid_log.version(),
        }
    }

    /// **A batch of root-water withdrawals**: for each `(flat cell index, volume)`, in the
    /// order given, exactly what `apply(Command::WithdrawPore { .. })` does for that cell —
    /// the cap at the cell's pore water, `transpiration_out`, the closed budget's
    /// atmosphere, the cell's damp and drainable marks — with what each cell gave
    /// (positive) pushed onto `gave`, one per entry. A plant layer's drink, which touches
    /// tens of thousands of cells a step, without a command per cell. The aquifer,
    /// `transpiration_out` and the atmosphere each take the batch's sum in one step, not
    /// each cell's receipt ([`crate::water`]'s `withdraw_pores`); a caller booking the
    /// receipts itself sums `gave` in order and adds the sum once, to agree to the bit.
    pub fn withdraw_pores(&mut self, cells: &[(usize, f64)], gave: &mut Vec<f64>) {
        crate::water::withdraw_pores(self, cells, gave);
    }

    /// [`World::withdraw_pores`] with its entries split by soil column over `threads` of the
    /// water pool (PAR-START): the same receipts, books and marks to the bit at any thread
    /// count; on the calling thread for a small batch or one that could run the aquifer
    /// short ([`crate::water`]'s `withdraw_pores_with`).
    pub fn withdraw_pores_with(&mut self, cells: &[(usize, f64)], gave: &mut Vec<f64>, threads: usize) {
        crate::water::withdraw_pores_with(self, cells, gave, threads);
    }

    /// [`World::withdraw_pores_with`] fanning out from `below` entries: for tests that make
    /// a small batch take the split path.
    #[doc(hidden)]
    pub fn withdraw_pores_below(&mut self, cells: &[(usize, f64)], gave: &mut Vec<f64>, threads: usize, below: usize) {
        crate::water::withdraw_pores_below(self, cells, gave, threads, below);
    }

    /// Add at most `vol` m³ of pore water at cell `i`: to the soil bucket its row lies in,
    /// capped by that bucket's room. Nothing in the saturated zone (full by rule) or in a cell
    /// with no pore space. Returns what it took. For the founding inventory
    /// ([`crate::hydrate`]); the running world moves pore water only through its phases and
    /// commands.
    pub(crate) fn add_pore_at(&mut self, i: usize, vol: f64) -> f64 {
        let plane = self.config.width as usize * self.config.depth as usize;
        let (col, y) = (i % plane, (i / plane) as u32);
        let mats = self.config.materials;
        let col = self.soil.soil_col(col);
        let Some(r) = self.soil.locate(col, y) else {
            return 0.0;
        };
        match self.soil.row_slot(&mats, r, y) {
            crate::soil::RowSlot::Layer { k, .. } => self.soil.add(&mats, r, k, vol),
            crate::soil::RowSlot::Saturated => 0.0,
        }
    }

    /// Rebuild the water active sets from the arrays, which is the only thing that can
    /// re-establish them after a snapshot, generation, or any other direct write. One
    /// full scan; the step calls it when a set says it is stale.
    ///
    /// It rebuilds the support-face lookup ([`SolidColumns`]) too: every path that writes
    /// `material` directly ends here, and so does a decoded world.
    pub(crate) fn rebuild_active_sets(&mut self) {
        // Every column awake: whatever wrote the arrays directly, nothing slept through it.
        self.water_sleep.state.reset();
        self.solid.rebuild(&self.config, &self.material);
        self.seep_sites = crate::water::SeepSites::default();
        let n = self.config.cells();
        let plane = self.config.width as usize * self.config.depth as usize;
        let height = self.config.height as usize;
        // Every height uses column masks; short columns retain one word.
        self.wet.reset_columns(n, plane);
        for y in 0..height {
            for col in 0..plane {
                let i = y * plane + col;
                if !self.material[i].is_solid() && self.free[i] > 0.0 {
                    self.wet.insert_at(y, col);
                }
            }
        }
        // The soil buckets follow the terrain: a world whose material was written directly
        // has its runs re-derived here, each row's water carried across.
        self.soil.ensure(&self.config, &self.material);
        // The drainable marks are a cache a decoded world does not carry.
        self.soil.refresh_drainable(&self.config.materials);
    }

    /// Study-only height control: append dry air without regenerating terrain, water,
    /// soil, stores or their cell indices. Call before constructing the simulation.
    #[cfg(feature = "profile")]
    pub fn profile_pad_height(&mut self, height: u32) -> anyhow::Result<()> {
        anyhow::ensure!(height >= self.config.height, "height control only appends air");
        if height == self.config.height { return Ok(()); }
        let mut config = self.config.clone();
        config.height = height;
        config.validate()?;
        self.config = config;
        let n = self.config.cells();
        std::sync::Arc::make_mut(&mut self.material).resize(n, Material::Air);
        self.free.resize(n);
        self.void_runs = VoidRuns::default();
        self.sky_memo = SkyMemo::default();
        self.rebuild_active_sets();
        Ok(())
    }

    /// Build the void-run geometry cache if the terrain has moved since it was built, or if
    /// this world has never built it — a fresh world, or one decoded from a snapshot. A
    /// clone keeps a valid cache (a clone shares the terrain, so it shares the geometry).
    ///
    /// One full scan of `material`, and the only writer of the cache. Called by the
    /// exchange before any worker reads geometry; the scan is inside the exchange timing,
    /// not hidden outside the tick.
    pub(crate) fn ensure_void_runs(&mut self) {
        if !self.void_runs.dirty && self.void_runs.version == self.terrain_version {
            return;
        }
        if !self.void_runs.dirty {
            crate::voxel_reader!(VoidRuns);
            if self.patch_void_runs() {
                return;
            }
        }
        crate::voxel_reader!(VoidRuns, whole);
        #[cfg(feature = "profile")]
        let _timer = crate::profile::start(crate::profile::Phase::VoidRuns);
        #[cfg(feature = "profile")]
        crate::profile::add(crate::profile::Count::VoidRunRebuilds, 1);
        let plane = self.config.width as usize * self.config.depth as usize;
        let height = self.config.height as usize;
        let VoidRuns {
            offset,
            runs,
            mask,
            soil,
            sky_floor,
            ..
        } = &mut self.void_runs;
        runs.clear();
        offset.clear();
        mask.clear();
        soil.clear();
        sky_floor.clear();
        offset.reserve(plane + 1);
        sky_floor.reserve(plane);
        let words = height.div_ceil(MASK_ROWS);
        mask.resize(plane * words, 0);
        soil.resize(plane * words, 0);
        for col in 0..plane {
            offset.push(runs.len() as u32);
            let mut floor = height as u32;
            let mut y = 0usize;
            while y < height {
                let m = self.material[y * plane + col];
                if m.is_solid() {
                    if m == Material::Soil {
                        soil[col * words + y / MASK_ROWS] |= 1u128 << (y % MASK_ROWS);
                    }
                    y += 1;
                    continue;
                }
                let mut top = y;
                while top + 1 < height && !self.material[(top + 1) * plane + col].is_solid() {
                    top += 1;
                }
                runs.push(VoidRun {
                    y0: y as u32,
                    top: top as u32,
                });
                if top + 1 == height {
                    floor = y as u32;
                }
                // A void run can cross any number of words, including a partial last
                // word. Never set padding rows beyond the world ceiling.
                let mut at = y;
                while at <= top {
                    let bit = at % MASK_ROWS;
                    let len = (MASK_ROWS - bit).min(top - at + 1);
                    mask[col * words + at / MASK_ROWS] |= run_bits(bit, len);
                    at += len;
                }
                y = top + 1;
            }
            sky_floor.push(floor);
        }
        offset.push(runs.len() as u32);
        let version = self.terrain_version;
        self.void_runs.version = version;
        self.void_runs.dirty = false;
    }

    /// **The void runs brought along from the terrain change record** (TERRAIN-EDITS): only
    /// the columns an edit since the cache's version touched are walked again, and spliced in
    /// where their runs lie — the runs are per column, so the result is exactly the whole
    /// build's. `false` (the cache left as it was) when the record cannot say what changed or
    /// more than a [`VOID_RUNS_LOCAL_SHARE`]th of the columns did: the whole build then.
    fn patch_void_runs(&mut self) -> bool {
        let plane = self.config.width as usize * self.config.depth as usize;
        let height = self.config.height as usize;
        let Some(edits) = self.solid_log.edits_since(self.void_runs.version, self.terrain_version) else {
            return false;
        };
        // A solidity flip moves runs; a solid-to-solid soil change moves only the soil mask
        // (WATER-FILM's retention, the pipes' bed roughness), and is walked again too.
        let soil_flip = |e: &crate::edit_log::Edit| (e.was == Material::Soil) != (e.now == Material::Soil);
        let mut cols: Vec<usize> = edits.filter(|e| e.flips() || soil_flip(e)).map(|e| e.cell as usize % plane).collect();
        cols.sort_unstable();
        cols.dedup();
        let vr = &mut self.void_runs;
        if cols.len() * VOID_RUNS_LOCAL_SHARE > plane || vr.offset.len() != plane + 1 || vr.soil.len() != vr.mask.len() {
            return false;
        }
        let words = height.div_ceil(MASK_ROWS);
        let mut fresh: Vec<VoidRun> = Vec::new();
        let mut at: Vec<(usize, u32, u32)> = Vec::with_capacity(cols.len());
        let mut same_counts = true;
        for &col in &cols {
            let start = fresh.len() as u32;
            let mut floor = height as u32;
            let mask = &mut vr.mask[col * words..(col + 1) * words];
            mask.fill(0);
            let soil = &mut vr.soil[col * words..(col + 1) * words];
            soil.fill(0);
            let mut y = 0usize;
            while y < height {
                let m = self.material[y * plane + col];
                if m.is_solid() {
                    if m == Material::Soil {
                        soil[y / MASK_ROWS] |= 1u128 << (y % MASK_ROWS);
                    }
                    y += 1;
                    continue;
                }
                let mut top = y;
                while top + 1 < height && !self.material[(top + 1) * plane + col].is_solid() {
                    top += 1;
                }
                fresh.push(VoidRun { y0: y as u32, top: top as u32 });
                if top + 1 == height {
                    floor = y as u32;
                }
                let mut k = y;
                while k <= top {
                    let bit = k % MASK_ROWS;
                    let len = (MASK_ROWS - bit).min(top - k + 1);
                    mask[k / MASK_ROWS] |= run_bits(bit, len);
                    k += len;
                }
                y = top + 1;
            }
            vr.sky_floor[col] = floor;
            let count = fresh.len() as u32 - start;
            same_counts &= count == vr.offset[col + 1] - vr.offset[col];
            at.push((col, start, count));
        }
        if same_counts {
            for &(col, start, count) in &at {
                let o = vr.offset[col] as usize;
                vr.runs[o..o + count as usize].copy_from_slice(&fresh[start as usize..(start + count) as usize]);
            }
        } else {
            // Splice: every column's runs in order, the walked ones from `fresh`.
            let mut runs = Vec::with_capacity(vr.runs.len() + fresh.len());
            let mut next = at.iter().peekable();
            let mut offset = Vec::with_capacity(plane + 1);
            for col in 0..plane {
                offset.push(runs.len() as u32);
                match next.peek() {
                    Some(&&(c, start, count)) if c == col => {
                        runs.extend_from_slice(&fresh[start as usize..(start + count) as usize]);
                        next.next();
                    }
                    _ => runs.extend_from_slice(&vr.runs[vr.offset[col] as usize..vr.offset[col + 1] as usize]),
                }
            }
            offset.push(runs.len() as u32);
            vr.runs = runs;
            vr.offset = offset;
        }
        vr.version = self.terrain_version;
        true
    }

    /// Serialize the whole world. Refuses nothing; `load` refuses other schemas.
    pub fn save(&self) -> Vec<u8> {
        crate::snapshot::encode(self)
    }

    /// Read a world back. Refuses another schema tag, corrupt bytes, and anything
    /// [`World::validate_loaded`] finds wrong with the world itself.
    pub fn load(bytes: &[u8]) -> anyhow::Result<World> {
        crate::snapshot::decode(bytes)
    }

    /// What a loaded world has to satisfy before it may replace a running one: a valid
    /// config, one entry per cell in each array, every fraction a real number in
    /// `0..=1` **and one its own material can actually hold** — no free water in a
    /// solid, no pore water where [`crate::Materials::pore_capacity`] is zero — a finite
    /// non-negative aquifer and finite ledger terms, and outlet and spring cells inside
    /// the world.
    ///
    /// The material check is not decoration: `VoxelView` hands both fractions straight
    /// out, while the store accounting reads free water only in voids and pore water
    /// only against the material's own capacity. A snapshot with free water in bedrock
    /// would draw and be queried as wet and weigh nothing at all.
    pub(crate) fn validate_loaded(&self) -> anyhow::Result<()> {
        self.config.validate()?;
        let n = self.config.cells();
        for (name, len) in [
            ("material", self.material.len()),
            ("free", self.free.len()),
        ] {
            ensure!(len == n, "{name} has {len} entries, not one per cell ({n})");
        }
        for (name, store) in [("free", &self.free)] {
            if let Some((i, bad)) = store
                .iter()
                .copied()
                .enumerate()
                .find(|&(_, f)| !(0.0..=1.0).contains(&f))
            {
                bail!("{name}[{i}] is {bad}, not a fraction in 0..=1");
            }
        }
        for (i, &m) in self.material.iter().enumerate() {
            ensure!(
                !m.is_solid() || self.free[i] == 0.0,
                "free[{i}] is {}, but {m:?} holds no free water",
                self.free[i]
            );
        }
        // The pipes' face discharges are either never sized (a world whose pipes have not run:
        // both empty) or one per column, both: `PipeFlow::ensure` sizes them no other way, so
        // any other length is a damaged file, not a world to quietly set at rest.
        let plane = self.config.water_grid().plane();
        let (px, pz) = (self.pipe_flow.x.len(), self.pipe_flow.z.len());
        ensure!(
            (px, pz) == (0, 0) || (px, pz) == (plane, plane),
            "the pipes hold {px} x and {pz} z discharges, not none or one per column ({plane})"
        );
        // The buckets are built for this terrain and this layering, every layer holds what
        // its pore space can, and the saturated zone fits the world.
        self.soil.validate(&self.config, &self.material)?;
        ensure!(
            self.aquifer_m3.is_finite() && self.aquifer_m3 >= 0.0,
            "the aquifer store is {}, not a volume",
            self.aquifer_m3
        );
        ensure!(
            self.atmosphere_m3.is_finite() && self.atmosphere_m3 >= 0.0,
            "the atmosphere store is {}, not a volume",
            self.atmosphere_m3
        );
        ensure!(
            self.config.closed_water_budget || self.atmosphere_m3 == 0.0,
            "an open-budget world holds no atmosphere, but this one holds {}",
            self.atmosphere_m3
        );
        ensure!(
            self.ledger.initial_stored.is_finite() && self.ledger.initial_stored >= 0.0,
            "initial_stored is {}, not a volume",
            self.ledger.initial_stored
        );
        for (name, flux) in [
            ("rain_in", self.ledger.rain_in),
            ("user_in", self.ledger.user_in),
            ("evaporation_out", self.ledger.evaporation_out),
            ("outlet_out", self.ledger.outlet_out),
            ("transpiration_out", self.ledger.transpiration_out),
            ("displaced_out", self.ledger.displaced_out),
            ("atmosphere_in", self.ledger.atmosphere_in),
            ("atmosphere_out", self.ledger.atmosphere_out),
            ("user_atmosphere_in", self.ledger.user_atmosphere_in),
            ("initial_atmosphere", self.ledger.initial_atmosphere),
        ] {
            ensure!(flux.is_finite(), "the ledger's {name} is {flux}");
        }
        let drains = self.lake_drain.iter().map(|&c| ("lake drain", Some(c)));
        for (name, cell) in [("outlet", self.outlet_cell), ("spring", self.spring_cell)]
            .into_iter()
            .chain(drains)
        {
            if let Some((x, y, z)) = cell {
                ensure!(
                    x < self.config.width && y < self.config.height && z < self.config.depth,
                    "the {name} cell ({x}, {y}, {z}) is outside a {}x{}x{} world",
                    self.config.width,
                    self.config.height,
                    self.config.depth
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod default_threads_tests {
    use super::threads_for;

    /// The board runs nothing else, so the tick takes every core but one (Wrysk,
    /// 2026-09-21). The one left over is what the presenter's submit, the display
    /// daemon's page flip and the OS run on; taking it too is what turns a 60 fps
    /// panel into a frozen one.
    #[test]
    fn the_default_thread_count_leaves_one_core_to_everything_that_is_not_the_tick() {
        assert_eq!(threads_for(8), 7, "eight cores, seven workers");
        assert_eq!(threads_for(4), 3);
        assert_eq!(threads_for(2), 1);
    }

    /// `available_parallelism` can report one, and a pool of zero workers is not a
    /// serial run — it is a run with nobody in it.
    #[test]
    fn a_single_core_still_gets_one_worker() {
        assert_eq!(threads_for(1), 1);
        assert_eq!(threads_for(0), 1, "a count the OS could not report is one");
    }
}

#[cfg(test)]
#[path = "world_record_tests.rs"]
mod record_tests;

#[cfg(test)]
#[path = "wet_stroke_tests.rs"]
mod wet_stroke_tests;

/// Retained allocation capacities; observation only.
impl crate::memory::HeapBytes for World {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        self.material.heap_bytes(r, &child(p, "material"));
        self.free.heap_bytes(r, &child(p, "free"));
        r.vec(&child(p, "lake_drain"), &self.lake_drain);
        self.soil.heap_bytes(r, &child(p, "soil"));
        self.pipe_flow.heap_bytes(r, &child(p, "pipe_flow"));
        self.wet.heap_bytes(r, &child(p, "wet"));
        self.void_runs.heap_bytes(r, &child(p, "void_runs"));
        self.solid.heap_bytes(r, &child(p, "solid"));
        self.sky_memo.heap_bytes(r, &child(p, "sky_memo"));
        self.water_scratch.heap_bytes(r, &child(p, "water_scratch"));
        self.water_sleep.heap_bytes(r, &child(p, "water_sleep"));
        self.seep_sites.heap_bytes(r, &child(p, "seep_sites"));
        self.solid_log.heap_bytes(r, &child(p, "solid_log"));
    }
}

/// Retained allocation capacities; observation only.
impl crate::memory::HeapBytes for VoidRuns {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        r.vec(&child(p, "offset"), &self.offset);
        r.vec(&child(p, "runs"), &self.runs);
        r.vec(&child(p, "mask"), &self.mask);
        r.vec(&child(p, "soil"), &self.soil);
        r.vec(&child(p, "sky_floor"), &self.sky_floor);
    }
}

/// Retained allocation capacities; observation only.
impl crate::memory::HeapBytes for SolidColumns {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        r.vec(&child(p, "bits"), &self.bits);
    }
}

/// Retained allocation capacities; observation only.
impl crate::memory::HeapBytes for SkyMemo {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        self.data.heap_bytes(r, p);
    }
}

impl crate::memory::HeapBytes for SkyMemoData {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        self.slots.heap_bytes(r, &child(p, "slots"));
    }
}

impl crate::memory::HeapBytes for SkyPages {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        let directory = child(p, "directory");
        let bytes = std::mem::size_of_val(&*self.segments);
        r.record(&directory, bytes, bytes);
        r.span(&directory, self.segments.as_ptr(), bytes);
        for segment in self.segments.iter() {
            segment.heap_bytes(r, &child(p, "values"));
        }
    }
}

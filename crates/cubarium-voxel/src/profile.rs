//! **Measurement only, and only with the `profile` feature.** Per-phase wall time and the
//! counts that explain it, for one process, in one place.
//!
//! Nothing here is part of the model: no rule reads it, no number depends on it, and with
//! the feature off the module does not exist and every timer call site is `#[cfg]`-ed away.
//! It lives in this crate rather than in three because the tick spans three layers and one
//! table of it is worth more than three — the [`Phase`] list therefore names the water
//! phases, the plant phases and the animal phases together, and each crate's own `profile`
//! feature turns its own timers on.
//!
//! **What the numbers are.** A [`Timer`] is one `Instant::now()` at the start of a phase
//! and one at its end, accumulated into a global `u64` of nanoseconds; a nested phase's
//! time is therefore also inside its parent's (the substep loop contains infiltrate, fall
//! and exchange). The timer itself costs about 40 ns per phase per tick on this machine,
//! which is 1e-3 of a 15 ms tick and 2e-2 of the 50 µs target — worth knowing when the
//! target is reached, negligible now, and the same for every phase.
//!
//! **Process-wide accumulation.** Atomic counters sum timed calls across threads. With
//! overlapped legs or worker calls, their elapsed times can overlap, so summed phase
//! times are not the tick's wall time.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// One timed phase of the coupled tick, in the order the tick runs them.
///
/// `Substeps` is the whole `water_substeps` loop and contains `Infiltrate`, `Fall` and
/// `Exchange`; `WorldStep`, `FloraStep` and `FaunaStep` are the three layers' whole steps
/// and contain everything under them. `WaterLeg` contains the overlapped water phases;
/// the water phases' **parts** (`SkyTops`, `VoidRuns`, `InfiltrateSet`, `FallSet`,
/// `Exchange*`) and the nested animal sense phases must not be added to their parents.
/// `Begin` also runs inside `SkyTops`. `Census` is the water census's own cost ([`census`]), outside
/// every other phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    WorldStep,
    Begin,
    Rain,
    Evaporate,
    SkyTops,
    VoidRuns,
    Substeps,
    Infiltrate,
    InfiltrateSet,
    Fall,
    FallSet,
    Exchange,
    ExchangeSet,
    ExchangeScan,
    ExchangeHeads,
    ExchangeOffers,
    ExchangeApply,
    /// The live exchange's parts (`water::exchange_run`), inside `Exchange`: the spring's
    /// share of the substep, the virtual pipes, the local rule, the sleep update and the
    /// sleeping pools' share.
    ExchangeSpring,
    ExchangePipes,
    ExchangeRule,
    ExchangeSleep,
    ExchangeShare,
    Drain,
    WaterTable,
    Spring,
    Outlet,
    Census,
    FloraStep,
    Prune,
    SkyCache,
    Drown,
    Light,
    Drink,
    Feed,
    Grow,
    Cover,
    Decompose,
    SeedBank,
    Propagate,
    FaunaStep,
    FaunaTerrain,
    FaunaMaintenance,
    FaunaSense,
    FaunaAct,
    FaunaBirths,
    FaunaDeaths,
    /// The overlapped tick's water leg: rain through outlet, on the calling thread while
    /// the plants and animals run beside it. Contains the water leaves.
    WaterLeg,
    /// The overlapped tick's water copied back from the read copy, inside the water leg.
    ReadCopy,
    /// The overlapped tick's planned drink withdrawn from the live world, beside the
    /// animal step.
    Settle,
    /// The plant layer's crown cache and reach index, refreshed at the end of its step.
    Crowns,
    FaunaField,
    FaunaBurrs,
    /// Inside `FaunaSense`: picking the due bodies and building the occupancy windows.
    FaunaWindows,
    /// Inside `FaunaSense`: the due bodies' observations and their controllers' answers.
    FaunaObserve,
    /// Inside `FaunaSense`: the reflexes and holding the actions (FAUNA-PAR: decided on the
    /// pool, applied in body order, the bailed bodies decided serially after).
    FaunaReflex,
    /// Inside `FaunaWindows`: the stand discs and pool tops read once for the stage.
    FaunaWindowRead,
    /// Inside `FaunaWindows`: the grids laid in bands and their lists joined.
    FaunaWindowLay,
    /// Remote perception, including its spatial bins, inside `FaunaWindows`.
    FaunaRemote,
    /// A light/loom receptor refresh inside the serial reflexes.
    FaunaLight,
    /// The flyer nectar plume read inside the serial reflexes.
    FaunaNectar,
    /// CALLS-REST: the menu lineages' intent records and decision inputs (their subject
    /// candidates), inside the observations (a brain's) and the reflexes (a heuristic's).
    FaunaIntent,
    /// Inside `FaunaObserve`: the material cones' ray fans, fruit judgement included.
    FaunaCone,
    /// Inside `FaunaCone`: a fruit cone's judgement of a hit (`fruit_at_hit`).
    FaunaConeFruit,
    /// ECS-S1b: the animal layer's roster ↔ component syncs: the scatters and gathers at the
    /// stages' mode switches (inside `FaunaStep`), and the pre-tick structural sync and the
    /// barrier (spawn, despawn, the end-of-tick refresh), which run outside it.
    FaunaSync,
    /// COLONY-BRIDGE: the colony boundary (`cubarium_voxel_colony`'s jobs: their plans and the
    /// one serial apply that writes the colonists' bodies), between the animals' reads and
    /// their act, outside `FaunaStep`.
    Colony,
}

impl Phase {
    pub const ALL: [Phase; 65] = [
        Phase::WorldStep,
        Phase::Begin,
        Phase::Rain,
        Phase::Evaporate,
        Phase::SkyTops,
        Phase::VoidRuns,
        Phase::Substeps,
        Phase::Infiltrate,
        Phase::InfiltrateSet,
        Phase::Fall,
        Phase::FallSet,
        Phase::Exchange,
        Phase::ExchangeSet,
        Phase::ExchangeScan,
        Phase::ExchangeHeads,
        Phase::ExchangeOffers,
        Phase::ExchangeApply,
        Phase::ExchangeSpring,
        Phase::ExchangePipes,
        Phase::ExchangeRule,
        Phase::ExchangeSleep,
        Phase::ExchangeShare,
        Phase::Drain,
        Phase::WaterTable,
        Phase::Spring,
        Phase::Outlet,
        Phase::Census,
        Phase::FloraStep,
        Phase::Prune,
        Phase::SkyCache,
        Phase::Drown,
        Phase::Light,
        Phase::Drink,
        Phase::Feed,
        Phase::Grow,
        Phase::Cover,
        Phase::Decompose,
        Phase::SeedBank,
        Phase::Propagate,
        Phase::FaunaStep,
        Phase::FaunaTerrain,
        Phase::FaunaMaintenance,
        Phase::FaunaSense,
        Phase::FaunaAct,
        Phase::FaunaBirths,
        Phase::FaunaDeaths,
        Phase::WaterLeg,
        Phase::ReadCopy,
        Phase::Settle,
        Phase::Crowns,
        Phase::FaunaField,
        Phase::FaunaBurrs,
        Phase::FaunaWindows,
        Phase::FaunaObserve,
        Phase::FaunaReflex,
        Phase::FaunaWindowRead,
        Phase::FaunaWindowLay,
        Phase::FaunaRemote,
        Phase::FaunaLight,
        Phase::FaunaNectar,
        Phase::FaunaIntent,
        Phase::FaunaCone,
        Phase::FaunaConeFruit,
        Phase::FaunaSync,
        Phase::Colony,
    ];
    pub const COUNT: usize = Phase::ALL.len();

    pub fn index(self) -> usize {
        self as usize
    }

    /// Whether this phase's time is inside another phase's.
    pub fn is_total(self) -> bool {
        matches!(
            self,
            Phase::WorldStep
                | Phase::FloraStep
                | Phase::FaunaStep
                | Phase::FaunaSense
                | Phase::Substeps
                | Phase::WaterLeg
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            Phase::WorldStep => "World::step (total)",
            Phase::Begin => "  begin (active-set check; also inside sky tops)",
            Phase::Rain => "  rain",
            Phase::Evaporate => "  evaporate",
            Phase::SkyTops => "    sky tops (part of rain/evaporate)",
            Phase::VoidRuns => "    void-run cache rebuild (part of its caller)",
            Phase::Substeps => "  substep loop (total)",
            Phase::Infiltrate => "    infiltrate",
            Phase::InfiltrateSet => "      wet snapshot (part of infiltrate)",
            Phase::Fall => "    fall",
            Phase::FallSet => "      wet snapshot (part of fall)",
            Phase::Exchange => "    exchange",
            Phase::ExchangeSet => "      set, masks, columns (part of exchange)",
            Phase::ExchangeScan => "      column heads (part of exchange)",
            Phase::ExchangeHeads => "      head passes (part of exchange)",
            Phase::ExchangeOffers => "      proposals (part of exchange)",
            Phase::ExchangeApply => "      accept and apply (part of exchange)",
            Phase::ExchangeSpring => "      spring share (part of exchange)",
            Phase::ExchangePipes => "      virtual pipes (part of exchange)",
            Phase::ExchangeRule => "      local rule (part of exchange)",
            Phase::ExchangeSleep => "      sleep update (part of exchange)",
            Phase::ExchangeShare => "      pool share (part of exchange)",
            Phase::Drain => "  drain",
            Phase::WaterTable => "  water_table",
            Phase::Spring => "  spring",
            Phase::Outlet => "  outlet",
            Phase::Census => "  water census (measurement, outside every phase)",
            Phase::FloraStep => "Flora::step (total)",
            Phase::Prune => "  prune_unsupported",
            Phase::SkyCache => "  sky cache",
            Phase::Drown => "  drown",
            Phase::Light => "  light",
            Phase::Drink => "  drink",
            Phase::Feed => "  feed (substrate)",
            Phase::Grow => "  grow",
            Phase::Cover => "  latticevine cover",
            Phase::Decompose => "  decompose",
            Phase::SeedBank => "  seed_bank",
            Phase::Propagate => "  propagate",
            Phase::FaunaStep => "Fauna::step (total)",
            Phase::FaunaTerrain => "  terrain",
            Phase::FaunaMaintenance => "  maintenance",
            Phase::FaunaSense => "  sense",
            Phase::FaunaAct => "  act",
            Phase::FaunaBirths => "  births",
            Phase::FaunaDeaths => "  deaths",
            Phase::WaterLeg => "water leg (total, overlapped tick)",
            Phase::ReadCopy => "  water copy-back from the read copy (part of the water leg)",
            Phase::Settle => "drink withdrawal (overlapped tick, beside the animal step)",
            Phase::Crowns => "  crown cache refresh",
            Phase::FaunaField => "  sense field update",
            Phase::FaunaBurrs => "  burrs",
            Phase::FaunaWindows => "    due bodies and occupancy windows (part of sense)",
            Phase::FaunaObserve => "    observations and controllers (part of sense)",
            Phase::FaunaWindowRead => "      stand discs and pool tops (part of the windows)",
            Phase::FaunaWindowLay => "      grids laid and joined (part of the windows)",
            Phase::FaunaReflex => "    reflexes and held actions (part of sense)",
            Phase::FaunaRemote => "      remote perception (part of windows)",
            Phase::FaunaLight => "      light and loom (part of reflexes)",
            Phase::FaunaNectar => "      nectar plume (part of reflexes)",
            Phase::FaunaIntent => "      intent records and subject candidates (part of observe and reflexes)",
            Phase::FaunaCone => "      material cone ray fans (part of observe)",
            Phase::FaunaConeFruit => "        fruit judgement at a cone hit (part of the cone)",
            Phase::FaunaSync => "animal roster/component syncs and barrier (ECS)",
            Phase::Colony => "colony boundary: the colonists' jobs and their body writes",
        }
    }
}

/// A count that explains a phase's cost: how much work it was handed, not how long it
/// took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    /// Wet cells `fall` visited after the bottom row, once per substep.
    FallCells,
    /// Wet cells `infiltrate` offered to the ground, once per substep.
    InfiltrateCells,
    /// Wet cells the local exchange offered water from, per substep.
    ExchangeWet,
    /// Columns it walked for heads and displacement targets, per substep.
    ExchangeColumns,
    /// Cells of the saturated band `water_table` scanned.
    WaterTableCells,
    /// Cells `drain` looked at: the drainable set since package D.
    DrainCells,
    /// Columns scanned by `rain` and `evaporate` (sky/open-water search included).
    ColumnScans,
    /// Cells the column searches of `rain`, `evaporate`, `drain` and `spring` walked.
    ColumnSearchCells,
    /// Stands the plant layer stepped.
    Stands,
    /// Sites with a `Ground` the plant layer walked.
    GroundSites,
    /// Root-box or mycelium-box voxel reads the plant layer made.
    BoxVoxels,
    /// Germination predicates the plant layer evaluated.
    GatesEvaluated,
    /// Sky-visibility rays cast (cache misses only).
    SkyRays,
    /// Animals the animal layer stepped.
    Animals,
    /// `reachable_foliage` queries the animal layer made.
    ReachQueries,
    /// Candidate faces the animal layer scored.
    CandidateFaces,
    /// Full cells (`free >= 1 - ROOM_EPS`) in the exchange's active set, per substep: the
    /// cells the head passes walk.
    ExchangeFull,
    /// Head passes the exchange actually ran (the early exit included), per substep.
    HeadPasses,
    /// Full-cell visits those passes made: full cells times passes run.
    HeadPassCells,
    /// Proposals the exchange made (edges, displacement splits counted separately).
    ExchangeEdges,
    /// Of those, the edges whose accepted volume was nonzero.
    ExchangeMoved,
    /// Cells whose free water the exchange's settlement changed (net per substep).
    ExchangeNet,
    /// Of the proposals, those landing **above** the giver's own row: a push displaced up
    /// a neighbour's run.
    ExchangeRaised,
    /// Cells `fall` actually moved water out of.
    FallMoved,
    /// Rebuilds of the terrain-owned void-run cache (terrain edits and fresh worlds).
    VoidRunRebuilds,
    /// Damp cells `drain` found over their field capacity and above the water table.
    DrainOver,
    /// Of those, the cells it actually moved pore water out of.
    DrainMoved,
    /// Rays the material cones marched.
    ConeRays,
    /// Cells those rays stepped through (the struck cell included).
    ConeCells,
    /// Of those, cells of empty air: no terrain, no free water, no occupancy at all.
    ConeEmptyCells,
    /// Whole-roster gathers of the animal bodies (components into the roster, ECS).
    FaunaGathers,
    /// Whole-roster scatters of the animal bodies (the roster into the components, ECS).
    FaunaScatters,
    /// SIM-SCOPE: pipe steps the virtual pipes ran (each is four passes over every column).
    PipeSteps,
    /// SIM-SCOPE: columns of the animals' occupancy grid re-laid (each walks the world's height).
    GridColumnsRelaid,
    /// SIM-SCOPE: stands the occupancy grid's re-lay read (those reaching a dirty column).
    GridStandsRelaid,
    /// SIM-SCOPE: columns the virtual pipes marked as moving this substep (a stirring face).
    SleepMarkedByPipes,
    /// SIM-SCOPE: columns marked as moving after the local exchange too.
    SleepMarkedAll,
    /// WATER-COPY: planes holding a free-water row the read copy's restore copies.
    ReadCopyPlanes,
    /// WATER-COPY: column masks the restore tested for those rows.
    ReadCopyColumnTests,
    /// WATER-COPY: free-water cells the restore copied.
    ReadCopyCells,
    /// WATER-COPY: wet-mask words the lend wrote (the read copy's wet set and the lend's own
    /// record of it).
    ReadCopyMaskWords,
    ActGroundProbes,
    ActGroundRuns,
    ActGroundEntries,
    SeedSitesDue,
    SeedSitesRefiled,
    /// FAUNA-FLOOR: stands whose bloom entry the controller stage read (every stand for a
    /// whole read; the replaced runs and the listed stands for a kept list brought up).
    BloomStandsRead,
    /// FAUNA-FLOOR: flower heads in the stage's bloom list.
    BloomHeads,
    /// FAUNA-FLOOR: times the bloom list's blocks were cut.
    BloomBlockCuts,
    /// FAUNA-FLOOR: whole-roster gathers a lane that only set bodies aside did not need.
    FaunaGathersSpared,
    GridStandRows,
    GridStandChanged,
    GridStandShift,
    GridPoolEdits,
    GridPoolRuns,
    BeaconStandReads,
    BeaconStandsChanged,
    BeaconEntriesKept,
    BeaconBloomReads,
    BeaconBloomGroups,
    BeaconFacesChanged,
    /// SCHEDULE: the stands in a spread plant step's slice, once per slice step.
    SliceStands,
    /// SCHEDULE: the walking-graph faces the animals' water map re-read.
    WaterMapFaces,
    /// SCHEDULE: the water map's nodes whose distance was searched again.
    WaterMapSearched,
    DrinkMapBuilds,
    DrinkMapRepairs,
    DrinkMapFaces,
    DrinkMapRelaxed,
    /// SCHEDULE: the animals' cue fields updated (detritus, fungal, film, scent).
    CueFieldUpdates,
    /// GC-FAUNA: ground-cover field sites on the change log an occupancy-grid patch read.
    GridFieldListed,
    /// GC-FAUNA: of those, the sites whose showing differed from what the grid had laid.
    GridFieldMoved,
    /// GC-FAUNA: field cells whose showing a grid re-lay read.
    GridFieldRelaid,
    /// GC-FAUNA: neighbourhood walks of the field (the cells whose discs may reach some columns).
    FieldNearCalls,
    /// GC-FAUNA: field cells those walks stepped over.
    FieldNearWalked,
    /// GC-FAUNA: of those, the cells handed to the caller (inside a column's reach).
    FieldNearOffered,
    /// GC-FAUNA: feeding-cone foliage hits not claimed by a stand (the field asked who claims).
    ConeFieldClaims,
    /// GC-FAUNA: field cells' showings those claims read.
    ConeFieldShown,
    /// GC-FAUNA: hunters' patrol scans (`choose_patch`).
    HuntScans,
    /// GC-FAUNA: field cells those scans stepped over.
    HuntFieldWalked,
    /// GC-FAUNA: of those, the cells inside a scan's reach.
    HuntFieldInScan,
    /// VINE-SLOPE: latticevine face eligibility checks (a fine count: [`add_fine`]).
    VineEligible,
    /// VINE-SLOPE: real-slope queries the eligibility checks computed (cache misses).
    SlopeQueries,
    /// VINE-SLOPE: cells those slope queries read ([`crate::slope::SLOPE_CELLS`] each).
    SlopeCells,
}

impl Count {
    pub const ALL: [Count; 83] = [
        Count::FallCells,
        Count::InfiltrateCells,
        Count::ExchangeWet,
        Count::ExchangeColumns,
        Count::WaterTableCells,
        Count::DrainCells,
        Count::ColumnScans,
        Count::ColumnSearchCells,
        Count::Stands,
        Count::GroundSites,
        Count::BoxVoxels,
        Count::GatesEvaluated,
        Count::SkyRays,
        Count::Animals,
        Count::ReachQueries,
        Count::CandidateFaces,
        Count::ExchangeFull,
        Count::HeadPasses,
        Count::HeadPassCells,
        Count::ExchangeEdges,
        Count::ExchangeMoved,
        Count::ExchangeNet,
        Count::ExchangeRaised,
        Count::FallMoved,
        Count::VoidRunRebuilds,
        Count::DrainOver,
        Count::DrainMoved,
        Count::ConeRays,
        Count::ConeCells,
        Count::ConeEmptyCells,
        Count::FaunaGathers,
        Count::FaunaScatters,
        Count::PipeSteps,
        Count::GridColumnsRelaid,
        Count::GridStandsRelaid,
        Count::SleepMarkedByPipes,
        Count::SleepMarkedAll,
        Count::ReadCopyPlanes,
        Count::ReadCopyColumnTests,
        Count::ReadCopyCells,
        Count::ReadCopyMaskWords,
        Count::ActGroundProbes,
        Count::ActGroundRuns,
        Count::ActGroundEntries,
        Count::SeedSitesDue,
        Count::SeedSitesRefiled,
        Count::BloomStandsRead,
        Count::BloomHeads,
        Count::BloomBlockCuts,
        Count::FaunaGathersSpared,
        Count::GridStandRows,
        Count::GridStandChanged,
        Count::GridStandShift,
        Count::GridPoolEdits,
        Count::GridPoolRuns,
        Count::BeaconStandReads,
        Count::BeaconStandsChanged,
        Count::BeaconEntriesKept,
        Count::BeaconBloomReads,
        Count::BeaconBloomGroups,
        Count::BeaconFacesChanged,
        Count::SliceStands,
        Count::WaterMapFaces,
        Count::WaterMapSearched,
        Count::DrinkMapBuilds,
        Count::DrinkMapRepairs,
        Count::DrinkMapFaces,
        Count::DrinkMapRelaxed,
        Count::CueFieldUpdates,
        Count::GridFieldListed,
        Count::GridFieldMoved,
        Count::GridFieldRelaid,
        Count::FieldNearCalls,
        Count::FieldNearWalked,
        Count::FieldNearOffered,
        Count::ConeFieldClaims,
        Count::ConeFieldShown,
        Count::HuntScans,
        Count::HuntFieldWalked,
        Count::HuntFieldInScan,
        Count::VineEligible,
        Count::SlopeQueries,
        Count::SlopeCells,
    ];
    pub const COUNT: usize = Count::ALL.len();

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Count::FallCells => "fall: wet cells visited (snapshot)",
            Count::InfiltrateCells => "infiltrate: wet cells visited",
            Count::ExchangeWet => "exchange: wet cells offering water",
            Count::ExchangeColumns => "exchange: columns walked",
            Count::WaterTableCells => "water_table: band cells scanned",
            Count::DrainCells => "drain: drainable cells scanned",
            Count::ColumnScans => "column scans (rain, evaporate, ...)",
            Count::ColumnSearchCells => "cells walked by those column searches",
            Count::Stands => "stands stepped",
            Count::GroundSites => "sites with a Ground",
            Count::BoxVoxels => "root/mycelium box voxel reads",
            Count::GatesEvaluated => "germination predicates evaluated",
            Count::SkyRays => "sky-visibility rays cast",
            Count::Animals => "animals stepped",
            Count::ReachQueries => "reachable_foliage queries",
            Count::CandidateFaces => "candidate faces scored",
            Count::ExchangeFull => "exchange: full cells in the active set",
            Count::HeadPasses => "exchange: head passes run",
            Count::HeadPassCells => "exchange: full-cell visits by the head passes",
            Count::ExchangeEdges => "exchange: proposals (edges)",
            Count::ExchangeMoved => "exchange: edges that moved water",
            Count::ExchangeNet => "exchange: cells whose water changed (net)",
            Count::ExchangeRaised => "exchange: proposals above the giver's row",
            Count::FallMoved => "fall: cells that moved water down",
            Count::VoidRunRebuilds => "void-run cache rebuilds",
            Count::DrainOver => "drain: damp cells over field capacity",
            Count::DrainMoved => "drain: cells that moved pore water",
            Count::ConeRays => "cone: rays marched",
            Count::ConeCells => "cone: cells stepped",
            Count::ConeEmptyCells => "cone: empty-air cells stepped",
            Count::FaunaGathers => "animal bodies: whole-roster gathers",
            Count::FaunaScatters => "animal bodies: whole-roster scatters",
            Count::PipeSteps => "pipes: steps run",
            Count::GridColumnsRelaid => "occupancy grid: columns re-laid",
            Count::GridStandsRelaid => "occupancy grid: stands read for the re-lay",
            Count::SleepMarkedByPipes => "sleep: columns the pipes marked moving",
            Count::SleepMarkedAll => "sleep: columns marked moving, pipes and exchange",
            Count::ReadCopyPlanes => "read copy: planes holding a row to copy",
            Count::ReadCopyColumnTests => "read copy: column masks tested",
            Count::ReadCopyCells => "read copy: free-water cells copied",
            Count::ReadCopyMaskWords => "read copy: wet-mask words written",
            Count::ActGroundProbes => "plant.act_ground: ground entries probed",
            Count::ActGroundRuns => "plant.act_ground: nonempty runs",
            Count::ActGroundEntries => "plant.act_ground: entries selected",
            Count::SeedSitesDue => "seed bank: scheduled sites taken before deduplication",
            Count::SeedSitesRefiled => "seed bank: scheduled sites filed under a new slice map",
            Count::BloomStandsRead => "blooms: stands read for the stage's list",
            Count::BloomHeads => "blooms: heads in the stage's list",
            Count::BloomBlockCuts => "blooms: block index cuts",
            Count::FaunaGathersSpared => "animal bodies: whole-roster gathers spared (set-aside lanes)",
            Count::GridStandRows => "grid splice: replacement stand records read",
            Count::GridStandChanged => "grid splice: changed stand keys or stocks",
            Count::GridStandShift => "grid splice: other stand records shifted",
            Count::GridPoolEdits => "grid splice: pool arrivals and departures",
            Count::GridPoolRuns => "grid splice: old pool runs visited",
            Count::BeaconStandReads => "beacon splice: replacement stands read",
            Count::BeaconStandsChanged => "beacon patch: changed stand entries",
            Count::BeaconEntriesKept => "beacon splice: retained entries copied",
            Count::BeaconBloomReads => "beacon patch: flower-phase members read",
            Count::BeaconBloomGroups => "beacon patch: bloom groups evaluated",
            Count::BeaconFacesChanged => "beacon patch: changed flower-phase slots",
            Count::SliceStands => "plant step: stands in the slice stepped",
            Count::WaterMapFaces => "water map: walking-graph faces re-read",
            Count::WaterMapSearched => "water map: nodes whose distance was searched again",
            Count::DrinkMapBuilds => "drinking map: whole builds started",
            Count::DrinkMapRepairs => "drinking map: source-flip repairs started",
            Count::DrinkMapFaces => "drinking map: faces checked for sources",
            Count::DrinkMapRelaxed => "drinking map: distance entries changed",
            Count::CueFieldUpdates => "cue fields updated",
            Count::GridFieldListed => "occupancy grid: field sites listed",
            Count::GridFieldMoved => "occupancy grid: listed field sites whose showing moved",
            Count::GridFieldRelaid => "occupancy grid: field showings read for the re-lay",
            Count::FieldNearCalls => "field near: neighbourhood walks",
            Count::FieldNearWalked => "field near: cells stepped over",
            Count::FieldNearOffered => "field near: cells in reach handed on",
            Count::ConeFieldClaims => "feeding cone: foliage hits asked of the field",
            Count::ConeFieldShown => "feeding cone: field showings read",
            Count::HuntScans => "hunt: patrol scans",
            Count::HuntFieldWalked => "hunt: field cells stepped over",
            Count::HuntFieldInScan => "hunt: field cells inside the scan",
            Count::VineEligible => "vines: face eligibility checks",
            Count::SlopeQueries => "ground slope: queries computed",
            Count::SlopeCells => "ground slope: cells read",
        }
    }
}

#[allow(clippy::declare_interior_mutable_const)]
const ZERO: AtomicU64 = AtomicU64::new(0);
static NANOS: [AtomicU64; Phase::COUNT] = [ZERO; Phase::COUNT];
static CALLS: [AtomicU64; Phase::COUNT] = [ZERO; Phase::COUNT];
static COUNTS: [AtomicU64; Count::COUNT] = [ZERO; Count::COUNT];

/// Start timing a phase. The time is accumulated when the returned value is dropped, so
/// the phase is the value's scope.
pub fn start(phase: Phase) -> Timer {
    Timer {
        phase,
        at: Instant::now(),
    }
}

/// One phase's timing, accumulated on drop.
pub struct Timer {
    phase: Phase,
    at: Instant,
}

impl Timer {
    /// Book the phase so far and start timing `phase` from here: consecutive parts of one
    /// phase with one clock read between them.
    pub fn next(&mut self, phase: Phase) {
        let now = Instant::now();
        let ns = now.duration_since(self.at).as_nanos() as u64;
        NANOS[self.phase.index()].fetch_add(ns, Ordering::Relaxed);
        CALLS[self.phase.index()].fetch_add(1, Ordering::Relaxed);
        self.phase = phase;
        self.at = now;
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        let now = Instant::now();
        let ns = now.duration_since(self.at).as_nanos() as u64;
        NANOS[self.phase.index()].fetch_add(ns, Ordering::Relaxed);
        CALLS[self.phase.index()].fetch_add(1, Ordering::Relaxed);
        timeline::mark(timeline::Mark::Phase(self.phase), self.at, now);
    }
}

/// PROFILE-1204: **the timeline**, off unless a measuring tool turns it on: every phase's and
/// named spot's start and end, with the thread it ran on, so a tool can line them up with a
/// sampling profiler's samples (`perf record -k mono`: `Instant` is `CLOCK_MONOTONIC` on
/// Linux) and see what ran on one thread while the pool idled. Phases book here only when
/// they end (a [`Timer::next`] part is not marked); spots only with the fine clocks on.
/// Measurement only, like the rest: no rule reads it.
pub mod timeline {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::Instant;

    /// What a mark is of.
    #[derive(Clone, Copy, Debug)]
    pub enum Mark {
        Phase(super::Phase),
        Spot(&'static str),
    }

    /// One mark: what, on which thread (numbered as each first marks), start and end.
    pub type Entry = (Mark, u32, Instant, Instant);

    static ON: AtomicBool = AtomicBool::new(false);
    static MARKS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    static NEXT: AtomicU32 = AtomicU32::new(0);
    thread_local! {
        static THREAD: u32 = NEXT.fetch_add(1, Ordering::Relaxed);
    }

    /// The thread that turned the timeline on: the only one it marks (the tick's own thread;
    /// the pool's per-body clocks stay off it, so it adds no lock between workers).
    static OWNER: AtomicU32 = AtomicU32::new(u32::MAX);

    /// Turn the timeline on (for the calling thread's marks only) or off; turning it on
    /// forgets what it held.
    pub fn set(on: bool) {
        if on {
            MARKS.lock().unwrap_or_else(|e| e.into_inner()).clear();
            OWNER.store(thread(), Ordering::Relaxed);
        }
        ON.store(on, Ordering::Relaxed);
    }

    /// This thread's number on the timeline.
    pub fn thread() -> u32 {
        THREAD.with(|t| *t)
    }

    #[inline]
    pub(super) fn mark(what: Mark, at: Instant, end: Instant) {
        if ON.load(Ordering::Relaxed) {
            let t = thread();
            if t == OWNER.load(Ordering::Relaxed) {
                MARKS.lock().unwrap_or_else(|e| e.into_inner()).push((what, t, at, end));
            }
        }
    }

    /// Everything marked since [`set`]`(true)`, emptied.
    pub fn take() -> Vec<Entry> {
        std::mem::take(&mut *MARKS.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Add to a count. `n` is work units, not a timing.
pub fn add(count: Count, n: u64) {
    COUNTS[count.index()].fetch_add(n, Ordering::Relaxed);
}

/// FAUNA-TRIM: **fine attribution is opt-in.** The phase clocks above ([`start`] and
/// [`add`]) are coarse: one clock read per phase per tick, what the app's running summary and
/// `gpu_water_probe`'s phase table report, and they always run with the feature on. The
/// fine clocks run per body, per rule evaluation or per item, often on the pool's workers
/// with shared atomics or the spot list's lock between them: the named spots ([`spot`]; the
/// GPU water leg's `gpu.*` spots excepted, they are per tick and the bench reads them), the
/// write-side rules ([`rules`]), the animal act's stages (`cubarium-voxel-fauna`'s
/// `act_profile`) and the phases and counts booked through [`start_fine`] and [`add_fine`].
/// They book nothing, and read no clock, until a measuring tool calls `set_fine(true)`.
/// Measurement only, like the rest: no rule reads it.
static FINE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turn the fine clocks on or off for the whole process ([`FINE`]).
pub fn set_fine(on: bool) {
    FINE.store(on, Ordering::Relaxed);
}

/// Whether the fine clocks are on ([`FINE`]).
#[inline]
pub fn fine() -> bool {
    FINE.load(Ordering::Relaxed)
}

/// The time now when the fine clocks are on, else `None`: the start of a fine measurement
/// booked later ([`rules::book`]).
#[inline]
pub fn now() -> Option<Instant> {
    fine().then(Instant::now)
}

/// [`start`] for a phase timed per body or per item: `None`, and no clock read, while the
/// fine clocks are off.
#[inline]
pub fn start_fine(phase: Phase) -> Option<Timer> {
    fine().then(|| start(phase))
}

/// [`add`] for a count made per body or per item: nothing while the fine clocks are off.
#[inline]
pub fn add_fine(count: Count, n: u64) {
    if fine() {
        add(count, n);
    }
}

pub fn nanos(phase: Phase) -> u64 {
    NANOS[phase.index()].load(Ordering::Relaxed)
}

pub fn calls(phase: Phase) -> u64 {
    CALLS[phase.index()].load(Ordering::Relaxed)
}

pub fn count(count: Count) -> u64 {
    COUNTS[count.index()].load(Ordering::Relaxed)
}

/// **Named spots** (PLANT-SPREAD E): ad hoc timed blocks named by a string, for finding a
/// phase's parts without a [`Phase`] each ([`crate::voxel_spot!`]). Measurement only.
pub mod spot {
    use std::sync::Mutex;
    use std::time::Instant;

    static SPOTS: Mutex<Vec<(&'static str, u64, u64)>> = Mutex::new(Vec::new());

    /// The GPU water leg's per-tick spots: coarse, kept with the fine clocks off
    /// (`scripts/sim-bench/reduce.py` requires `gpu.follow`).
    const COARSE: &str = "gpu.";

    /// Whether spot `name` books now: always for the coarse `gpu.*` spots, otherwise only
    /// with the fine clocks on ([`super::FINE`]).
    #[inline]
    fn on(name: &str) -> bool {
        super::fine() || name.starts_with(COARSE)
    }

    /// One spot's timing, booked on drop.
    pub struct SpotTimer {
        name: &'static str,
        at: Option<Instant>,
    }

    pub fn start(name: &'static str) -> SpotTimer {
        SpotTimer { name, at: on(name).then(Instant::now) }
    }

    impl Drop for SpotTimer {
        fn drop(&mut self) {
            if let Some(at) = self.at {
                let now = Instant::now();
                book(self.name, now.duration_since(at).as_nanos() as u64);
                super::timeline::mark(super::timeline::Mark::Spot(self.name), at, now);
            }
        }
    }

    fn book(name: &'static str, ns: u64) {
        book_many(name, ns, 1);
    }

    /// Book `calls` timings of spot `name` that took `ns` between them at once: work timed
    /// across a pool's tasks and booked once (`water.rs`'s sky bands).
    pub fn book_many(name: &'static str, ns: u64, calls: u64) {
        if !on(name) {
            return;
        }
        let mut spots = SPOTS.lock().unwrap_or_else(|e| e.into_inner());
        match spots.iter_mut().find(|s| s.0 == name) {
            Some(s) => {
                s.1 += ns;
                s.2 += calls;
            }
            None => spots.push((name, ns, calls)),
        }
    }

    /// Book `n` items at the spot `name` untimed: its calls count them, its time stays zero.
    pub fn count(name: &'static str, n: u64) {
        book_many(name, 0, n);
    }

    /// Consecutive spots with one clock read between them ([`crate::voxel_seq!`]). A sequence
    /// is on or off as a whole, by its first spot when it starts.
    pub struct Seq {
        name: &'static str,
        at: Option<Instant>,
    }

    pub fn seq(name: &'static str) -> Seq {
        Seq { name, at: on(name).then(Instant::now) }
    }

    impl Seq {
        pub fn next(&mut self, name: &'static str) {
            if let Some(at) = self.at {
                let now = Instant::now();
                book(self.name, now.duration_since(at).as_nanos() as u64);
                super::timeline::mark(super::timeline::Mark::Spot(self.name), at, now);
                self.at = Some(now);
            }
            self.name = name;
        }
    }

    impl Drop for Seq {
        fn drop(&mut self) {
            if let Some(at) = self.at {
                let now = Instant::now();
                book(self.name, now.duration_since(at).as_nanos() as u64);
                super::timeline::mark(super::timeline::Mark::Spot(self.name), at, now);
            }
        }
    }

    /// Every spot timed since the last [`reset`]: name, nanoseconds, calls.
    pub fn read() -> Vec<(&'static str, u64, u64)> {
        SPOTS.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn reset() {
        SPOTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Forget everything: what a warm-up is separated from the measured window with.
pub fn reset() {
    spot::reset();
    for p in Phase::ALL {
        NANOS[p.index()].store(0, Ordering::Relaxed);
        CALLS[p.index()].store(0, Ordering::Relaxed);
    }
    for c in Count::ALL {
        COUNTS[c.index()].store(0, Ordering::Relaxed);
    }
    for r in Reader::ALL {
        READER_NS[r as usize].store(0, Ordering::Relaxed);
        READER_WHOLE[r as usize].store(0, Ordering::Relaxed);
    }
    rules::reset();
}

/// **A reader of the terrain** (TERRAIN-EDITS' readout, `terrain_edit_cost`): each system
/// built from terrain times what it spends bringing itself to a new terrain — a local patch
/// from the change record, or a whole rebuild — so a dig's cost reads by reader. Timed only
/// on the branch that follows a terrain change, never on a current cache's read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    /// The edit itself: `World::apply_batch`'s writes and commit.
    Apply,
    VoidRuns,
    SkyMemo,
    /// The overlapped tick's read copy taking the terrain (`take_readable_from`).
    ReadCopy,
    SeepSites,
    RouteGraph,
    LiveGrid,
    LitterGraph,
    ScentGraph,
    LightMemo,
    Beacons,
    ConeGrid,
    FaceSky,
    /// The plants' sky cache: the sites recomputed after an edit.
    FloraSky,
    /// The plants' sky cache: deciding which sites an edit dropped.
    FloraSkyDrop,
    RootBoxes,
    TurfAccess,
    VineLight,
}

impl Reader {
    pub const ALL: [Reader; 18] = [
        Reader::Apply,
        Reader::VoidRuns,
        Reader::SkyMemo,
        Reader::ReadCopy,
        Reader::SeepSites,
        Reader::RouteGraph,
        Reader::LiveGrid,
        Reader::LitterGraph,
        Reader::ScentGraph,
        Reader::LightMemo,
        Reader::Beacons,
        Reader::ConeGrid,
        Reader::FaceSky,
        Reader::FloraSky,
        Reader::FloraSkyDrop,
        Reader::RootBoxes,
        Reader::TurfAccess,
        Reader::VineLight,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Reader::Apply => "apply",
            Reader::VoidRuns => "void runs",
            Reader::SkyMemo => "sky memo",
            Reader::ReadCopy => "read copy",
            Reader::SeepSites => "seep sites",
            Reader::RouteGraph => "route graph",
            Reader::LiveGrid => "live grid",
            Reader::LitterGraph => "litter graph",
            Reader::ScentGraph => "scent graph",
            Reader::LightMemo => "light memo",
            Reader::Beacons => "beacons",
            Reader::ConeGrid => "cone grid",
            Reader::FaceSky => "face sky",
            Reader::FloraSky => "flora sky",
            Reader::FloraSkyDrop => "flora sky drop",
            Reader::RootBoxes => "root boxes",
            Reader::TurfAccess => "turf access",
            Reader::VineLight => "vine light",
        }
    }
}

static READER_NS: [AtomicU64; Reader::ALL.len()] = [ZERO; Reader::ALL.len()];

/// **The "before" arm** of the readout: with this set, the terrain change record answers no
/// reader of material diffs ([`crate::edit_log::TerrainLog::edits_since`] returns `None`, and
/// the readers keyed on the terrain version alone go back to it), so every reader made local
/// by TERRAIN-EDITS rebuilds globally as it did before. The solidity view (the route graph,
/// the water's sleep) is untouched: it was local before. Measurement only.
static RECORD_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set [`RECORD_OFF`].
pub fn set_record_off(off: bool) {
    RECORD_OFF.store(off, Ordering::Relaxed);
}

/// [`RECORD_OFF`].
pub fn record_off() -> bool {
    RECORD_OFF.load(Ordering::Relaxed)
}
static READER_WHOLE: [AtomicU64; Reader::ALL.len()] = [ZERO; Reader::ALL.len()];

/// Book `ns` of terrain refresh to `reader`; `whole` when it rebuilt globally.
pub fn reader(reader: Reader, ns: u64, whole: bool) {
    READER_NS[reader as usize].fetch_add(ns, Ordering::Relaxed);
    if whole {
        READER_WHOLE[reader as usize].fetch_add(1, Ordering::Relaxed);
    }
}

/// The nanoseconds booked to `reader` since the last [`reset`], and its whole rebuilds.
pub fn reader_ns(reader: Reader) -> (u64, u64) {
    (READER_NS[reader as usize].load(Ordering::Relaxed), READER_WHOLE[reader as usize].load(Ordering::Relaxed))
}

/// Time a terrain refresh of `reader` from here to the guard's drop; [`ReaderTimer::whole`]
/// marks it a global rebuild.
pub fn reader_timer(reader: Reader) -> ReaderTimer {
    ReaderTimer { reader, at: Instant::now(), whole: false }
}

/// [`reader_timer`]'s guard.
pub struct ReaderTimer {
    reader: Reader,
    at: Instant,
    whole: bool,
}

impl ReaderTimer {
    /// It rebuilt globally.
    pub fn whole(&mut self) {
        self.whole = true;
    }
}

impl Drop for ReaderTimer {
    fn drop(&mut self) {
        reader(self.reader, self.at.elapsed().as_nanos() as u64, self.whole);
    }
}

/// FAUNA-PAR: **per-rule cost of the animal controller stage's write side** (the override
/// rules in `cubarium-voxel-fauna`'s `controllers`, in their priority order) and of the
/// births' parts. Each slot holds the nanoseconds spent in the rule, the bodies it ran for
/// (its guard held and it was evaluated) and the bodies it took over (it answered).
///
/// Measurement only, like the rest of this module. The accumulators are global atomics: a
/// rule evaluated on several threads at once adds its threads' times, so a slot is CPU
/// time summed over workers, not wall time.
pub mod rules {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    macro_rules! rule_table {
        ($($v:ident => $n:literal),* $(,)?) => {
            /// One timed rule or births part.
            #[derive(Clone, Copy, Debug, PartialEq, Eq)]
            pub enum Rule { $($v),* }
            impl Rule {
                pub const ALL: &'static [Rule] = &[$(Rule::$v),*];
                /// Its short name on the census's `fauna-rules:` / `fauna-births:` lines.
                pub fn name(self) -> &'static str {
                    match self { $(Rule::$v => $n),* }
                }
            }
        };
    }

    rule_table! {
        // The write side, in priority order (`controllers`).
        Pressed => "pressed",
        Rove => "rove",
        BrainBody => "brain_body",
        GliderFruit => "glider_fruit",
        ForageLeave => "forage_leave",
        HerdPull => "herd_pull",
        RoamYoung => "roam_young",
        Retract => "retract",
        NestSeek => "nest_seek",
        Flee => "flee",
        Defend => "defend",
        Bed => "bed",
        Roost => "roost",
        Nurse => "nurse",
        FedRest => "fed_rest",
        Shallows => "shallows",
        RoamReflex => "roam_reflex",
        Graze => "graze",
        Shore => "shore",
        Water => "water",
        Catch => "catch",
        Patrol => "patrol",
        CarcassYield => "carcass_yield",
        HostSeek => "host_seek",
        Pack => "pack",
        VineNest => "vine_nest",
        Light => "light",
        Forced => "forced",
        Drop => "drop",
        Wade => "wade",
        LureDay => "lure_day",
        Groom => "groom",
        Pace => "pace",
        Steer => "steer_commit",
        Intent => "intent",
        Hold => "hold_tap",
        // The shared caches warmed before the parallel pass (route graphs, beacons, ...).
        Warm => "warm",
        // FAUNA-GROW: the shared caches' parts, wherever they are brought up (the warm-up or
        // a rule): the walking route graphs' water read, their deep-node diffs, re-wettings,
        // graphs kept across a terrain change and graphs built; the beacons' refresh; the
        // roost ledges' rebuilds.
        WarmWater => "warm_water",
        WarmDeep => "warm_deep",
        WarmRewet => "warm_rewet",
        WarmKept => "warm_kept",
        WarmBuild => "warm_build",
        WarmBeacons => "warm_beacons",
        LedgesBuild => "ledges_build",
        // FAUNA-GROW: the nest queries' parts, wherever they run (the vine-nest rule, the
        // births' site queries): a larva layer's stand and vine goals, the nearest vine nest
        // face, the vine egg site at the mouth.
        LarvaStand => "larva_stand",
        LarvaVine => "larva_vine",
        NestTarget => "nest_target",
        NestScan => "nest_scan",
        VineEgg => "vine_egg",
        // The serial apply pass of the bodies' claims and own writes.
        Apply => "apply",
        // The serial lane: bodies whose frozen decision bailed, decided on the live layer.
        Serial => "serial",
        // The births' parts (`reproduce`), in their order.
        BirthClutch => "clutch_fate",
        BirthShore => "shore_eggs",
        BirthEligibility => "eligibility",
        BirthQuery => "lay_query",
        BirthGestate => "gestate",
        BirthLay => "lay",
        BirthHatch => "hatch",
        BirthLarva => "larva",
        BirthColony => "colony",
        BirthDormant => "dormant_eggs",
        BirthInsert => "insert",
    }

    impl Rule {
        pub const COUNT: usize = Rule::ALL.len();
        pub fn index(self) -> usize {
            self as usize
        }
        /// Whether it is a births part rather than a write-side rule.
        pub fn is_birth(self) -> bool {
            self.index() >= Rule::BirthClutch.index()
        }
    }

    #[allow(clippy::declare_interior_mutable_const)]
    const ZERO: AtomicU64 = AtomicU64::new(0);
    static NANOS: [AtomicU64; Rule::COUNT] = [ZERO; Rule::COUNT];
    static RAN: [AtomicU64; Rule::COUNT] = [ZERO; Rule::COUNT];
    static TOOK: [AtomicU64; Rule::COUNT] = [ZERO; Rule::COUNT];

    /// Book one evaluation of `rule` that started at `at` ([`super::now`]: `None` while the
    /// fine clocks are off, and then nothing is booked), and whether it took the body over.
    pub fn book(rule: Rule, at: Option<Instant>, took: bool) {
        let Some(at) = at else { return };
        let ns = at.elapsed().as_nanos() as u64;
        NANOS[rule.index()].fetch_add(ns, Ordering::Relaxed);
        RAN[rule.index()].fetch_add(1, Ordering::Relaxed);
        TOOK[rule.index()].fetch_add(u64::from(took), Ordering::Relaxed);
    }

    /// `[nanoseconds, bodies run for, bodies taken over]` for `rule`, since the start.
    pub fn read(rule: Rule) -> [u64; 3] {
        let k = rule.index();
        [NANOS[k].load(Ordering::Relaxed), RAN[k].load(Ordering::Relaxed), TOOK[k].load(Ordering::Relaxed)]
    }

    pub(super) fn reset() {
        for k in 0..Rule::COUNT {
            NANOS[k].store(0, Ordering::Relaxed);
            RAN[k].store(0, Ordering::Relaxed);
            TOOK[k].store(0, Ordering::Relaxed);
        }
    }
}

/// **FAUNA-GROW: the equality oracles** of the indexed queries that replaced whole scans:
/// with [`oracle::set`] on, each indexed query also runs the scan it replaced and books
/// whether the two answered the same. Off (the default), each query reads one relaxed flag.
/// Measurement only, like everything in this module.
pub mod oracle {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    macro_rules! check_table {
        ($($v:ident => $n:literal),* $(,)?) => {
            /// One checked query.
            #[derive(Clone, Copy, Debug, PartialEq, Eq)]
            pub enum Check { $($v),* }
            impl Check {
                pub const ALL: &'static [Check] = &[$(Check::$v),*];
                /// Its short name on the census's `oracle:` line.
                pub fn name(self) -> &'static str {
                    match self { $(Check::$v => $n),* }
                }
            }
        };
    }

    check_table! {
        // The nearest covered wall faces of a vine nest search (`nest_target_where`).
        NestNear => "nest_near",
        // A larva layer's vaulttree host (`larva_stand_goal`).
        LarvaStand => "larva_stand",
        // A grazer's crowd on a face it scores (`film_faces`).
        GrazeCrowd => "graze_crowd",
        BeaconFlowers => "beacon_flowers",
        FruitReach => "fruit_reach",
        // FAUNA-GROW-4: the roam reflex's scored faces, reach tested first (`roam_faces`).
        RoamFaces => "roam_faces",
        // FAUNA-MAPS-1: the forage index's answers against the scans they replaced: the
        // glider's fruit by sight (stands, wall faces, larva faces, remembered food by key),
        // its tree check (stands, vine hosts), and its roost and refuge (stands, ledges).
        ForageFruit => "forage_fruit",
        ForageCheck => "forage_check",
        ForageRoost => "forage_roost",
        // FAUNA-MAPS-2 (PLANT-CLOCK, M2): the plant layer's change list against the whole
        // comparisons it replaced: the occupancy grid's bytes after a patch against a full
        // rebuild, the beacons after a listed patch against today's whole live read, a flower
        // fan's bucketed bloom test against the scan of every bloom, and a frozen nectar
        // smell's stage lures against the roster's.
        GridPatch => "grid_patch",
        BeaconsPatch => "beacons_patch",
        BloomHit => "bloom_hit",
        // FAUNA-FLOOR: the stage's bloom list kept and brought up by the change list, against
        // a whole read.
        BloomsPatch => "blooms_patch",
        NectarLures => "nectar_lures",
        // FAUNA-MAPS-3: a lineage's wade mask kept between water reads (M3, approximate by
        // design: up to `route_water_every_s` plus a tick a lineage old) against a fresh read
        // and resolve; a difference is a mask a fresh read would change.
        WadeMaskAge => "wade_mask_age",
        // PLANT-SPREAD C: what a spread plant step's splices patched, against a full rebuild:
        // the crowns and their reach index, the beacons, the forage index's plant kinds.
        CrownsSplice => "crowns_splice",
        BeaconsSplice => "beacons_splice",
        ForageSplice => "forage_splice",
        // PLANT-SPREAD F: the vines' faces filed by their roots' slices, kept up to date, against
        // a fresh filing; the animals' grid ground patched from the listed ground, against
        // the whole comparison.
        VineSlices => "vine_slices",
        GroundListed => "ground_listed",
        // M5: old routed straight-line choice versus the nearest water by walk. Not a patch
        // oracle: a comparison of two rules, so it differs wherever M5 chose a nearer water
        // by walk (by design; `water_walk_gap` has the steps).
        WaterChoice => "water_choice",
        // ORACLE-CHECK: the water field's walk (M5) against a search from the snail alone,
        // over the field's own facts.
        WaterWalk => "water_walk",
    }

    impl Check {
        pub const COUNT: usize = Check::ALL.len();
    }

    static ON: AtomicBool = AtomicBool::new(false);
    #[allow(clippy::declare_interior_mutable_const)]
    const ZERO: AtomicU64 = AtomicU64::new(0);
    static CHECKED: [AtomicU64; Check::COUNT] = [ZERO; Check::COUNT];
    static DIFFER: [AtomicU64; Check::COUNT] = [ZERO; Check::COUNT];

    /// Turn the oracles on or off (process-wide).
    pub fn set(on: bool) {
        ON.store(on, Ordering::Relaxed);
    }

    /// Whether the oracles run.
    pub fn on() -> bool {
        ON.load(Ordering::Relaxed)
    }

    /// Book one check of `check`, and whether the indexed answer equalled the scan's.
    pub fn book(check: Check, same: bool) {
        CHECKED[check as usize].fetch_add(1, Ordering::Relaxed);
        DIFFER[check as usize].fetch_add(u64::from(!same), Ordering::Relaxed);
    }

    static WATER_GAP: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    static WATER_PAIRS: AtomicU64 = AtomicU64::new(0);
    static WATER_OLD_ONLY: AtomicU64 = AtomicU64::new(0);
    static WATER_NEW_ONLY: AtomicU64 = AtomicU64::new(0);

    /// M5: for differing targets, old minus new walk steps. Missing routes are
    /// counted separately, never treated as zero-length walks.
    pub fn water_choice(same: bool, old: Option<u32>, new: Option<u32>) {
        book(Check::WaterChoice, same);
        if same { return }
        match (old, new) {
            (Some(a), Some(b)) => {
                WATER_GAP.fetch_add(i64::from(a) - i64::from(b), Ordering::Relaxed);
                WATER_PAIRS.fetch_add(1, Ordering::Relaxed);
            }
            (Some(_), None) => { WATER_OLD_ONLY.fetch_add(1, Ordering::Relaxed); }
            (None, Some(_)) => { WATER_NEW_ONLY.fetch_add(1, Ordering::Relaxed); }
            _ => {}
        }
    }

    /// [different finite pairs, summed old-minus-new steps, old only, new only].
    pub fn water_walk_gap() -> [i64; 4] {
        [WATER_PAIRS.load(Ordering::Relaxed) as i64, WATER_GAP.load(Ordering::Relaxed),
            WATER_OLD_ONLY.load(Ordering::Relaxed) as i64, WATER_NEW_ONLY.load(Ordering::Relaxed) as i64]
    }

    /// `[checks, differences]` for `check`, since the start.
    pub fn read(check: Check) -> [u64; 2] {
        let k = check as usize;
        [CHECKED[k].load(Ordering::Relaxed), DIFFER[k].load(Ordering::Relaxed)]
    }
}

/// **The water census**: which cells each water phase changed in one tick, and the shape
/// of the water the tick left (`design/handoffs/voxel-water-algorithms-2026-09-22.md`,
/// "Proposed next work"). Measurement only, like everything in this module.
///
/// A driver opens a tick with [`census::begin_tick`] and closes it with
/// [`census::end_tick`]; in between, every water phase call is bracketed by
/// [`census::before`] and [`census::after`], which snapshot the wet set's free water and
/// compare, so a cell counts for a phase when that call left it different (a cell a call
/// fills and empties again is not seen: that is gross movement inside one call, and the
/// exchange's own edge counts are where gross movement is measured). Outside an open tick
/// every bracket is one thread-local flag read, and nothing is stored. All of it is timed
/// as [`Phase::Census`] and none of it inside any other phase.
///
/// Per tick, at the close: wet and full cells, vertical wet runs, distinct wet columns, the
/// free-depth histogram, and which phases changed which cells — so the cells no phase
/// touched (sleeping's ceiling per cell) and the 8 × 8-column tiles none of whose water
/// was touched (its ceiling per tile) fall out of the same pass.
pub mod census {
    use std::cell::{Cell, RefCell};

    use super::{Phase, start};
    use crate::World;

    /// The water phases, as the census attributes changes to them. A rain pulse
    /// (`Command::RainPulse`) counts as `Rain`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Tag {
        Rain,
        Evaporate,
        Infiltrate,
        Fall,
        Exchange,
        Drain,
        WaterTable,
        Spring,
        Outlet,
    }

    impl Tag {
        pub const ALL: [Tag; 9] = [
            Tag::Rain,
            Tag::Evaporate,
            Tag::Infiltrate,
            Tag::Fall,
            Tag::Exchange,
            Tag::Drain,
            Tag::WaterTable,
            Tag::Spring,
            Tag::Outlet,
        ];
        pub const COUNT: usize = Tag::ALL.len();

        pub fn index(self) -> usize {
            self as usize
        }

        fn bit(self) -> u16 {
            1 << self as u16
        }

        pub fn name(self) -> &'static str {
            match self {
                Tag::Rain => "rain (and rain pulses)",
                Tag::Evaporate => "evaporation",
                Tag::Infiltrate => "infiltration",
                Tag::Fall => "fall",
                Tag::Exchange => "exchange",
                Tag::Drain => "drain",
                Tag::WaterTable => "water table",
                Tag::Spring => "spring and re-entry",
                Tag::Outlet => "outlet",
            }
        }
    }

    /// The depth histogram's lower edges, in cell units: bin 0 is below `EDGES[0]`, bin
    /// `k` is `[EDGES[k-1], EDGES[k])`, bin 9 is `[1e-1, full)` and bin 10 is full
    /// (`free >= 1 - 1e-12`, the exchange's own `ROOM_EPS`).
    pub const EDGES: [f64; 9] = [1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2, 1e-1];
    pub const BINS: usize = EDGES.len() + 2;
    const FULL: f64 = 1.0 - 1e-12;

    /// A tile of columns for the per-tile sleeping ceiling: `TILE` × `TILE` columns.
    pub const TILE: usize = 8;

    const FLOW: u16 = (1 << Tag::Fall as u16) | (1 << Tag::Exchange as u16);
    const EVAPORATION: u16 = 1 << Tag::Evaporate as u16;

    /// Sums over the census ticks; divide by `ticks` (or `substeps`) for a mean.
    #[derive(Clone, Debug, Default)]
    pub struct Totals {
        /// Ticks the census closed.
        pub ticks: u64,
        /// Wet cells at the close of each tick.
        pub wet: u64,
        /// Of those, full ones.
        pub full: u64,
        /// Vertical runs of wet cells (a wet cell whose cell below is dry or solid starts
        /// one).
        pub runs: u64,
        /// Columns holding any wet cell.
        pub columns: u64,
        /// Wet cells by free depth, [`EDGES`].
        pub depth: [u64; BINS],
        /// Wet cells within 1e-6 of full and not full: a packed cell a sideways debit left
        /// short, which the next `fall` repacks.
        pub nearly_full: u64,
        /// Cells any phase changed in the tick (wet at its start or its close).
        pub touched: u64,
        /// Of those, cells whose free water at the close differs from the start: net.
        pub net: u64,
        /// Cells each phase changed in the tick, however many of its calls did.
        pub by_tag: [u64; Tag::COUNT],
        /// Cells each phase changed, summed over its calls (four substeps count four).
        pub per_call: [u64; Tag::COUNT],
        /// Wet cells at the close that no phase changed: sleeping's per-cell ceiling.
        pub untouched_wet: u64,
        /// Wet cells at the close that only evaporation changed.
        pub evaporation_only: u64,
        /// Wet cells at the close that neither fall nor exchange changed.
        pub flow_quiet: u64,
        /// Tiles holding water at the close.
        pub tiles_wet: u64,
        /// Of those, tiles none of whose cells any phase changed, and their wet cells.
        pub tiles_asleep: u64,
        pub wet_in_asleep_tiles: u64,
        /// The same with evaporation's changes ignored.
        pub tiles_asleep_but_evaporation: u64,
        pub wet_in_asleep_but_evaporation_tiles: u64,
        /// Exchange substeps seen, and per substep (summed): its active wet cells, those
        /// with no nonzero accepted edge in or out, and the wet runs and wet columns of
        /// its masks.
        pub substeps: u64,
        pub exchange_wet: u64,
        pub exchange_no_edge: u64,
        pub exchange_runs: u64,
        pub exchange_columns: u64,
        /// Per substep (summed): active wet cells not full under a wet cell, whose head
        /// is their run's top.
        pub exchange_unpacked: u64,
        /// Per substep (summed): the exchange's proposals by the giver's free depth,
        /// [`EDGES`] — the work a depth threshold would remove, not just the cells.
        pub edges_by_depth: [u64; BINS],
        /// The same, from **unpacked** givers only.
        pub edges_by_depth_unpacked: [u64; BINS],
        /// Net-changed cells by the size of their change over the tick, `|end - start|`
        /// binned on [`EDGES`] — how far a sleep tolerance would have to reach.
        pub net_by_size: [u64; BINS],
    }

    /// One exchange substep's shape, handed over from inside the exchange.
    pub struct Substep {
        pub wet: u64,
        pub no_edge: u64,
        pub runs: u64,
        pub columns: u64,
        pub unpacked: u64,
        pub edge_depth: [u64; BINS],
        pub edge_depth_unpacked: [u64; BINS],
    }

    /// The histogram bin of a free depth, [`EDGES`].
    #[inline]
    pub fn bin(f: f64) -> usize {
        if f >= FULL {
            BINS - 1
        } else {
            EDGES.iter().take_while(|&&e| f >= e).count()
        }
    }

    #[derive(Default)]
    struct State {
        stamp: u32,
        mark: Vec<u32>,
        snap: Vec<(u32, f64)>,
        mask: Vec<u16>,
        first: Vec<f64>,
        list: Vec<u32>,
        column: Vec<u32>,
        tile_wet: Vec<u32>,
        tile_awake: Vec<u16>,
        totals: Totals,
    }

    impl State {
        fn ensure(&mut self, n: usize, plane: usize, tiles: usize) {
            if self.mark.len() != n {
                self.mark = vec![0; n];
                self.mask = vec![0; n];
                self.first = vec![0.0; n];
                self.list.clear();
            }
            if self.column.len() != plane {
                self.column = vec![0; plane];
            }
            if self.tile_wet.len() != tiles {
                self.tile_wet = vec![0; tiles];
                self.tile_awake = vec![0; tiles];
            }
        }

        fn next_stamp(&mut self) -> u32 {
            self.stamp = self.stamp.wrapping_add(1);
            if self.stamp == 0 {
                self.mark.fill(0);
                self.column.fill(0);
                self.stamp = 1;
            }
            self.stamp
        }

        fn touch(&mut self, i: usize, tag: Tag, old: f64) {
            if self.mask[i] == 0 {
                self.list.push(i as u32);
                self.first[i] = old;
            }
            self.mask[i] |= tag.bit();
        }
    }

    thread_local! {
        static OPEN: Cell<bool> = const { Cell::new(false) };
        static STATE: RefCell<State> = RefCell::new(State::default());
    }

    fn dims(w: &World) -> (usize, usize, usize, usize) {
        let width = w.config.width as usize;
        let plane = width * w.config.depth as usize;
        let tiles_x = width.div_ceil(TILE);
        let tiles = tiles_x * (w.config.depth as usize).div_ceil(TILE);
        (plane, width, tiles_x, tiles)
    }

    /// Whether a census tick is open on this thread.
    #[inline]
    pub fn open() -> bool {
        OPEN.with(Cell::get)
    }

    /// Open a census tick: everything the water phases do until [`end_tick`] is counted.
    /// A rain pulse applied after this and before the step counts in this tick.
    pub fn begin_tick(w: &World) {
        let _t = start(Phase::Census);
        let (plane, _, _, tiles) = dims(w);
        STATE.with(|s| s.borrow_mut().ensure(w.config.cells(), plane, tiles));
        OPEN.with(|o| o.set(true));
    }

    /// Snapshot the wet set before a phase call. `None` (nothing stored) outside a tick.
    pub fn before(w: &World, tag: Tag) -> Option<Tag> {
        if !open() {
            return None;
        }
        let _t = start(Phase::Census);
        STATE.with(|s| {
            let s = &mut *s.borrow_mut();
            let stamp = s.next_stamp();
            s.snap.clear();
            for i in w.wet.members() {
                s.mark[i] = stamp;
                s.snap.push((i as u32, w.free[i]));
            }
        });
        Some(tag)
    }

    /// Compare after the call [`before`] opened: every snapshot cell whose water changed,
    /// and every cell that is wet now and was not, is the phase's.
    pub fn after(w: &World, tag: Option<Tag>) {
        let Some(tag) = tag else {
            return;
        };
        let _t = start(Phase::Census);
        STATE.with(|s| {
            let s = &mut *s.borrow_mut();
            let stamp = s.stamp;
            let mut changed = 0u64;
            let snap = std::mem::take(&mut s.snap);
            for &(i, old) in &snap {
                let i = i as usize;
                if w.free[i] != old {
                    s.touch(i, tag, old);
                    changed += 1;
                }
            }
            s.snap = snap;
            for i in w.wet.members() {
                if s.mark[i] != stamp {
                    s.touch(i, tag, 0.0);
                    changed += 1;
                }
            }
            s.totals.per_call[tag.index()] += changed;
        });
    }

    /// One exchange substep's gross-movement shape, from inside the exchange.
    pub fn exchange_substep(sub: Substep) {
        let _t = start(Phase::Census);
        STATE.with(|s| {
            let t = &mut s.borrow_mut().totals;
            t.substeps += 1;
            t.exchange_wet += sub.wet;
            t.exchange_no_edge += sub.no_edge;
            t.exchange_runs += sub.runs;
            t.exchange_columns += sub.columns;
            t.exchange_unpacked += sub.unpacked;
            for k in 0..BINS {
                t.edges_by_depth[k] += sub.edge_depth[k];
                t.edges_by_depth_unpacked[k] += sub.edge_depth_unpacked[k];
            }
        });
    }

    /// Close the tick: the water's shape now, and who changed what.
    pub fn end_tick(w: &World) {
        if !open() {
            return;
        }
        let _t = start(Phase::Census);
        OPEN.with(|o| o.set(false));
        let (plane, width, tiles_x, tiles) = dims(w);
        STATE.with(|s| {
            let s = &mut *s.borrow_mut();
            let stamp = s.next_stamp();
            let t = &mut s.totals;
            t.ticks += 1;
            s.tile_wet.fill(0);
            s.tile_awake.fill(0);
            let tile_of = |col: usize| {
                let (z, x) = (col / width, col % width);
                (z / TILE) * tiles_x + x / TILE
            };
            for i in w.wet.members() {
                let f = w.free[i];
                t.wet += 1;
                let b = bin(f);
                if b == BINS - 1 {
                    t.full += 1;
                } else if f >= 1.0 - 1e-6 {
                    t.nearly_full += 1;
                }
                t.depth[b] += 1;
                let col = i % plane;
                if i < plane || !(w.free[i - plane] > 0.0 && !w.material[i - plane].is_solid()) {
                    t.runs += 1;
                }
                if s.column[col] != stamp {
                    s.column[col] = stamp;
                    t.columns += 1;
                }
                s.tile_wet[tile_of(col)] += 1;
                let m = s.mask[i];
                if m == 0 {
                    t.untouched_wet += 1;
                } else if m == EVAPORATION {
                    t.evaporation_only += 1;
                }
                if m & FLOW == 0 {
                    t.flow_quiet += 1;
                }
            }
            for &i in &s.list {
                let i = i as usize;
                let m = s.mask[i];
                s.mask[i] = 0;
                t.touched += 1;
                if w.free[i] != s.first[i] {
                    t.net += 1;
                    t.net_by_size[bin((w.free[i] - s.first[i]).abs())] += 1;
                }
                for tag in Tag::ALL {
                    if m & tag.bit() != 0 {
                        t.by_tag[tag.index()] += 1;
                    }
                }
                s.tile_awake[tile_of(i % plane)] |= m;
            }
            s.list.clear();
            for k in 0..tiles {
                let wet = u64::from(s.tile_wet[k]);
                if wet == 0 {
                    continue;
                }
                t.tiles_wet += 1;
                if s.tile_awake[k] == 0 {
                    t.tiles_asleep += 1;
                    t.wet_in_asleep_tiles += wet;
                }
                if s.tile_awake[k] & !EVAPORATION == 0 {
                    t.tiles_asleep_but_evaporation += 1;
                    t.wet_in_asleep_but_evaporation_tiles += wet;
                }
            }
        });
    }

    /// Everything the census has summed since the last [`reset`].
    pub fn totals() -> Totals {
        STATE.with(|s| s.borrow().totals.clone())
    }

    /// Forget the sums (the per-cell buffers are kept, and are clean between ticks).
    pub fn reset() {
        STATE.with(|s| s.borrow_mut().totals = Totals::default());
    }
}

#[cfg(test)]
mod tests {
    use super::census::{self, Tag};
    use crate::{Command, Config, Material, World, water};

    /// A bedrock floor, a soil cell, a two-cell column of water beside a dry cell, a drop over
    /// dry air and a film on the soil, under evaporation: every kind of change the census
    /// attributes.
    fn pond() -> World {
        let mut w = World::empty(Config {
            width: 4,
            height: 4,
            depth: 1,
            voxel_m: 1.0,
            seed: 7,
            evaporation_m_per_s: 1e-3,
            ..Config::default()
        });
        w.apply(Command::SetMaterial {
            x: 3,
            y: 1,
            z: 0,
            material: Material::Soil,
        });
        // The drop at (2, 3) falls through dry air: the pipes keep the full column at x 0 from
        // making room under its top cell within three ticks, so the column alone shows no fall.
        for (x, y, volume_m3) in [(0, 1, 1.0), (0, 2, 0.5), (2, 3, 0.25), (3, 2, 1e-6)] {
            w.apply(Command::AddWater {
                x,
                y,
                z: 0,
                volume_m3,
            });
        }
        w
    }

    /// A spot booked by count (REVIEW-SIM-FIX) adds its items to the spot's calls and nothing
    /// to its time; a timed call beside it still adds one call.
    ///
    /// FAUNA-TRIM: with the fine clocks off, a spot, a fine count and a rule book nothing,
    /// the GPU leg's coarse `gpu.*` spots and the coarse phases still book; turned on, the fine
    /// ones book again. One test, because the switch is process-wide.
    #[test]
    fn a_counted_spot_adds_its_items_untimed() {
        use super::{Count, Phase, rules::Rule};
        let calls = |name| super::spot::read().into_iter().find(|s| s.0 == name).map(|s| (s.1, s.2));
        super::set_fine(false);
        let (count, rule, phase) = (super::count(Count::ConeFieldShown), super::rules::read(Rule::Hold)[1], super::calls(Phase::FaunaStep));
        super::spot::count("fauna_trim.off", 3);
        drop(super::spot::start("fauna_trim.off"));
        drop(super::spot::seq("fauna_trim.off"));
        super::spot::count("gpu.fauna_trim", 3);
        super::add_fine(Count::ConeFieldShown, 4);
        super::rules::book(Rule::Hold, super::now(), true);
        assert!(super::start_fine(Phase::FaunaCone).is_none());
        drop(super::start(Phase::FaunaStep));
        assert_eq!(calls("fauna_trim.off"), None);
        assert_eq!(calls("gpu.fauna_trim"), Some((0, 3)));
        assert_eq!(super::count(Count::ConeFieldShown), count);
        assert_eq!(super::rules::read(Rule::Hold)[1], rule);
        assert_eq!(super::calls(Phase::FaunaStep), phase + 1);
        super::set_fine(true);
        super::add_fine(Count::ConeFieldShown, 4);
        super::rules::book(Rule::Hold, super::now(), true);
        assert_eq!(super::count(Count::ConeFieldShown), count + 4);
        assert_eq!(super::rules::read(Rule::Hold)[1], rule + 1);
        super::spot::count("review_sim_fix.counted", 5);
        super::spot::count("review_sim_fix.counted", 2);
        assert_eq!(calls("review_sim_fix.counted"), Some((0, 7)));
        drop(super::spot::start("review_sim_fix.counted"));
        assert_eq!(calls("review_sim_fix.counted").map(|c| c.1), Some(8));
    }

    #[test]
    fn a_census_tick_counts_the_water_and_leaves_the_world_as_it_was() {
        let mut plain = pond();
        let mut counted = pond();
        census::reset();
        for _ in 0..3 {
            water::step(&mut plain, 1);
            census::begin_tick(&counted);
            water::step(&mut counted, 1);
            census::end_tick(&counted);
        }
        assert_eq!(plain, counted, "the census changed the world");
        assert!(!census::open(), "end_tick closes the tick");

        let t = census::totals();
        assert_eq!(t.ticks, 3);
        assert_eq!(t.depth.iter().sum::<u64>(), t.wet);
        assert!(t.full <= t.wet && t.runs <= t.wet && t.columns <= t.runs);
        assert!(t.net <= t.touched && t.untouched_wet <= t.wet);
        // The column spreads into its dry neighbour, the film soaks in, the open surfaces
        // evaporate: each phase is seen, and nothing a closed budget does not run is.
        for tag in [Tag::Fall, Tag::Exchange, Tag::Evaporate, Tag::Infiltrate] {
            assert!(t.by_tag[tag.index()] > 0, "{} saw nothing", tag.name());
        }
        assert_eq!(t.by_tag[Tag::Rain.index()], 0);
        assert_eq!(t.substeps, 12, "four substeps a tick");
        assert!(t.exchange_no_edge <= t.exchange_wet);

        // Outside a tick nothing is stored.
        water::step(&mut counted, 1);
        assert_eq!(census::totals().ticks, 3);
        assert_eq!(census::totals().substeps, 12);
    }
}

/// The founding wall trace, which also builds without this feature.
pub use crate::founding_profile as founding;

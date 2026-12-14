//! **The bellwing's nesting life** (BELLWING-LIFE, Wrysk 2026-12-03 and 2026-12-07; the
//! entries in `design/fauna.md`, "The bellwing"):
//! "a female holds a patch of flowering plants, builds one small nest and raises one or two
//! young at a time; no crown larvae; numbers follow the count of flower patches". It replaces
//! the bellwing's insect life (eggs on hosts, crown larvae): there is no other path.
//!
//! A lineage with a [`Nesting`] table ([`crate::FounderPhysiology::nest`]) breeds only here
//! (its animal rule is off, `reproduction.breeds = false`):
//!
//! - **Sex** ([`female`]): a keyed draw on the body's id ([`is_female`]), half and half, born
//!   1:1; an arriving group is set female and male in turn, so it arrives as pairs.
//! - **The pair** (Wrysk 2026-12-07: "the male for that patch should also do chasing off"): a
//!   patch has two seats, its female (the claimant) and one male. A male with no seat that is
//!   inside a held patch whose male seat is free takes it at the next step (in id order); one
//!   male a patch, one patch a male. A dead resident's seat is free again. With
//!   [`Nesting::brood_needs_male`] a female starts a brood only while her patch has its male;
//!   there is no mating event beyond that. The seats live on the claim itself ([`Patch::male`]
//!   and [`NestState::seat`]), not in the Veilhound's bond tables: a bond there is a weighted,
//!   decaying tie between pack members with its own sides and saves, and a two-seat claim
//!   needs only two ids that the nesting step checks each time it runs.
//! - **The patch** ([`Patch`]): a female with no patch claims the disc around where she is
//!   when it holds [`Nesting::patch_units`] flowering units within [`Nesting::patch_radius_m`]
//!   (a flowering unit: a nectar plant in flower, or an open latticevine bloom, [`units`]).
//!   Her disc's radius is the distance to the `patch_units`-th nearest unit, so a dense stand
//!   of flowers makes a small territory and a sparse one a wide one. Claims never overlap
//!   (two discs' centres are at least their radii apart), so no flower is in two claims.
//!   Claims are proposals read from the frozen claim map and resolved in id order, the first
//!   that still fits winning ([`step`]). A patch whose units fall under
//!   [`Nesting::keep_units`] for [`Nesting::patch_grace_s`] is lost.
//! - **Seeking** (BELLWING-LIFE-FIX2: "a bird that needs a patch goes looking for one; a male
//!   that needs a mate goes looking for a female with a patch"): at each nesting step a female
//!   with no patch is given the nearest free patch within [`Nesting::seek_m`] (the free patches
//!   the flowers hold beside every claim, [`free_discs`], rebuilt each step from the flowering
//!   units' grid, never a scan of bodies), a male with no seat the nearest held patch with its
//!   male seat free; it flies there ([`steer_own`]) and, inside it, she claims it (the disc round
//!   where she is, else that patch's disc) and he takes the seat. Every such leg (home, to the
//!   nest, to the goal, out of a shunned patch) follows the ground and climbs what blocks it
//!   ([`leg_lift`], BELLWING-DECLINE).
//! - **Why the patch holds the numbers**: nectar cannot. The world makes about 1,700 times
//!   what a patch's female drinks (`/build/scratch/SPECIES/rimling-bird-bellwing-2026-12-03.md`
//!   §7), so only the claim rule limits breeding: one female per patch, one brood at a time.
//! - **The territory** ([`ClaimMap`], [`intrusion`]): either resident chases off another
//!   bellwing that sips inside its patch: the sip is broken, the resident takes the intruder as
//!   its chase target ([`NestState::chase`]) and flies at it for [`Nesting::chase_s`], and the
//!   intruder, shunning the patch for [`Nesting::shun_s`], flies straight out of it
//!   ([`steer_own`]: both on their flight controllers, so the chase costs each the motor it
//!   flies; there is no other charge). The residents never chase each other, nor their own
//!   fledged young inside [`Nesting::young_grace_s`]. With [`Nesting::stay_home`] a resident
//!   outside its patch flies back to it. Where claims cover the flowers, a floater goes hungry
//!   and dies of the starvation the layer already has; nothing leaves the world (Wrysk
//!   2026-12-07: "theres nowhere to leave to").
//! - **The nest** ([`Nest`]): one at a time, on the flowering plant nearest her patch's centre
//!   (the plant's support face), else on the face below her. She lays 2 eggs when her reserve
//!   pays for them above her feeding floor, 1 once she has waited [`Nesting::lay_wait_s`] and
//!   can pay one. Eggs incubate [`Nesting::incubation_s`] (she need not sit on them), then the nestlings are owed growth toward
//!   [`Nesting::fledge_fraction`] of an adult over [`Nesting::nestling_s`] ([`Nest::owed`]).
//!   She feeds them only when she is at the nest (within [`Nesting::feed_m`], level distance),
//!   from her reserve above [`Nesting::feed_floor`] of its cap (she pays the mass: reserve to
//!   nest is a move inside her stored totals, [`crate::Animal::stored_organic`]). She flies back
//!   to the nest when the young are owed [`Nesting::visit_share`] of their growth and her
//!   reserve can pay it, and drinks in her patch between visits ([`steer_own`]). The young grow
//!   as fast as she feeds them: a step she brings under [`Nesting::feed_short_share`] of the
//!   growth that fell due runs the unfed clock, and unfed for [`Nesting::brood_starve_s`] the
//!   brood fails to the litter at the nest; so does a nest whose mother dies ([`lose_nest`]).
//!   Grown, the young fledge as bodies at the nest. A new brood only after the last ended: no
//!   sooner than [`Nesting::brood_interval_s`] after the last began when it fledged, and
//!   [`Nesting::retry_s`] after it failed.
//! - **Arrival** (`cubarium-voxel-sim`'s arrival check): the lineage arrives as pairs for
//!   [`Nesting::arrival_share`] of the free patches the flowers hold when it is checked
//!   ([`free_patches`], [`arriving_pairs`]), one female and one male each ([`NestState::female`]).
//!
//! The nest and its young are not bodies and are not drawn (no art exists yet).

use cubarium_voxel::{DT, VoxelView, Wrap, WrapM};
use cubarium_voxel_flora::{CropPhase, DepositKind, Flora, FloraView, Site, SpurPhase, Taken};
use serde::{Deserialize, Serialize};

use crate::{Animal, Founder};

/// **A lineage's nesting table** ([`crate::FounderPhysiology::nest`]): every number a knob with
/// a registry row (`fauna.founders.<lineage>.nest.*`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Nesting {
    /// Flowering units a female must find inside her claim (the parent's call, 2026-12-07;
    /// the design note's budget: ~26 patches on the wide world, ~110 on the 512 world). 50.
    pub patch_units: f64,
    /// The widest claim, metres: a female claims only when `patch_units` units lie within
    /// this of her. 6.
    pub patch_radius_m: f64,
    /// A held patch whose units fall below this is losing: after `patch_grace_s` under it, it
    /// is lost. 25 (half the claim).
    pub keep_units: f64,
    /// Seconds a patch may stay under `keep_units` before it is lost. 2 world days.
    pub patch_grace_s: f64,
    /// Eggs incubate this long, seconds. 1.75 world days (a hummingbird's ~16 days on the
    /// 40-day biological year's scale, 9 real days a world day).
    pub incubation_s: f64,
    /// Nestlings grow to fledging over this, seconds, at full feeding. 2.25 world days
    /// (~20 days).
    pub nestling_s: f64,
    /// Eggs when her reserve pays for them. 2.
    pub brood_well_fed: u32,
    /// Eggs when it does not after `lay_wait_s`. 1.
    pub brood_lean: u32,
    /// Seconds a ready holder waits to afford a full brood before laying a lean one. 0.5 world day.
    pub lay_wait_s: f64,
    /// One egg's organic matter, × the adult `body_max`. 0.1 (a hummingbird egg is about a
    /// tenth of its mother).
    pub egg_fraction: f64,
    /// A young fledges at this organic matter, × `body_max`. 0.6.
    pub fledge_fraction: f64,
    /// The share of a fledgling's matter that is structure; the rest is its reserve. 0.85.
    pub fledge_body_share: f64,
    /// She lays and feeds only from reserve above this share of her reserve cap, so a brood
    /// never starves her. 0.25.
    pub feed_floor: f64,
    /// A step that pays less than this share of the growth that fell due in it runs the brood's
    /// unfed clock; one that pays it stops the clock (the young grow as fast as they are fed).
    /// 0.25.
    pub feed_short_share: f64,
    /// A brood unfed this long fails, seconds. 1 world day.
    pub brood_starve_s: f64,
    /// No new brood sooner than this after the last began, seconds, when the last fledged (after
    /// a failed one, [`Nesting::retry_s`]). Half a biological year: two broods a year (the
    /// design note's recommendation, "two successive broods of two").
    pub brood_interval_s: f64,
    /// The life's clock, seconds: claims, the nest and its feeding run this often. 10.
    pub step_s: f64,
    /// A holder senses an intruder at her flowers within this of herself, metres. 8.
    pub chase_sense_m: f64,
    /// A chase's length, seconds: the resident flies at the intruder this long (the intruder
    /// flies out of the patch while it shuns it); each pays the motor it flies. 3.
    pub chase_s: f64,
    /// A driven-off body shuns the patch this long, seconds. 1 world day.
    pub shun_s: f64,
    /// A holder tolerates her own fledged young this long after they fledge, seconds. 1 world day.
    pub young_grace_s: f64,
    /// A female starts a brood only while her patch has its male (the parent's call, the owner
    /// may veto). Off: a lone holder breeds too.
    pub brood_needs_male: bool,
    /// Nests can be preyed on. Off; the knob is here, nothing reads it yet (brief call 5).
    pub nest_predation: bool,
    /// She feeds the nestlings only within this of the nest, metres (level distance from the
    /// nest's plant). 1.
    pub feed_m: f64,
    /// She flies back to the nest when the nestlings are owed this share of their whole growth
    /// (egg to fledging), or the rest of it, and her reserve can pay that. 0.05: about twenty
    /// visits a brood, one every ~80 s at the default nestling time.
    pub visit_share: f64,
    /// A resident (a holder, or a patch's male) outside its patch flies back to it (the
    /// parent's call, BELLWING-LIFE-FIX: "a pair holds a patch of flowers"). On.
    pub stay_home: bool,
    /// The share of the free patches an arriving group fills, as pairs (at least one pair, at
    /// most the roster's ceiling). 0.5.
    pub arrival_share: f64,
    /// How far a floater knows of a place to settle, metres (BELLWING-LIFE-FIX2): a female with
    /// no patch flies to the nearest free patch within this, a male with no seat to the nearest
    /// held patch whose male seat is free. 64 (half the 512 world's side: about three quarters
    /// of that map, a minute or so of flight at the bellwing's cruise).
    pub seek_m: f64,
    /// After a brood that failed, she may lay again this long after the failure, seconds; the
    /// `brood_interval_s` wait applies after a brood that fledged. 1 world day.
    pub retry_s: f64,
}

impl Default for Nesting {
    fn default() -> Nesting {
        Nesting::derived(cubarium_voxel::weather::EcologyClocks::DEFAULT)
    }
}

impl Nesting {
    /// The bellwing's table under `clocks` (day-stated defaults follow `clocks.day_s`).
    pub fn derived(clocks: cubarium_voxel::weather::EcologyClocks) -> Nesting {
        let day = clocks.day_s;
        Nesting {
            patch_units: 50.0,
            patch_radius_m: 6.0,
            keep_units: 25.0,
            patch_grace_s: 2.0 * day,
            incubation_s: 1.75 * day,
            nestling_s: 2.25 * day,
            brood_well_fed: 2,
            brood_lean: 1,
            lay_wait_s: 0.5 * day,
            egg_fraction: 0.1,
            fledge_fraction: 0.6,
            fledge_body_share: 0.85,
            feed_floor: 0.25,
            feed_short_share: 0.25,
            brood_starve_s: day,
            brood_interval_s: 0.5 * clocks.bio_year_s,
            step_s: 10.0,
            chase_sense_m: 8.0,
            chase_s: 3.0,
            shun_s: day,
            young_grace_s: day,
            brood_needs_male: true,
            nest_predation: false,
            feed_m: 1.0,
            visit_share: 0.05,
            stay_home: true,
            arrival_share: 0.5,
            seek_m: 64.0,
            retry_s: day,
        }
    }

    fn step_ticks(&self) -> u64 {
        cubarium_voxel::ticks_at_least_one(self.step_s.max(DT))
    }
}

/// The keyed draw's domain for a body's sex.
const DOMAIN_SEX: u64 = 0xB311_5E70_0000_0001;

/// **Female** (a keyed draw on `id`, half and half): what claims a patch and breeds.
pub fn is_female(id: u64) -> bool {
    let mut z = id ^ DOMAIN_SEX;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    z & 1 == 0
}

/// **Whether body `a` is female**: its sex as set at arrival ([`NestState::female`]), else the
/// keyed draw on its id ([`is_female`]).
pub fn female(a: &Animal) -> bool {
    a.nesting.female.unwrap_or_else(|| is_female(a.id))
}

/// **How many pairs arrive** for `free` free patches: `share` of them (floored), at least one,
/// and no more than `ceiling` bodies hold (at least one pair still).
pub fn arriving_pairs(free: usize, share: f64, ceiling: usize) -> usize {
    if free == 0 {
        return 0;
    }
    let want = if share.is_finite() && share > 0.0 { (share * free as f64).floor() as usize } else { 0 };
    want.min(ceiling / 2).max(1)
}

/// **A held patch**: the disc a female claimed, and how long it has stood under its keep line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Patch {
    pub x_m: f64,
    pub z_m: f64,
    pub r_m: f64,
    pub low_s: f64,
    /// The patch's male (his id), while the seat is taken. For the skewgaze (RS-SKEWGAZE,
    /// [`crate::skewgaze`]): the holder's mate as its bond names it, refreshed at each of its
    /// steps, so the claim map knows both residents.
    pub male: Option<u64>,
    /// RS-SKEWGAZE: the nest site the ground is anchored at (a skewgaze's ground is a disc round
    /// its nest); `None` for a bellwing's patch.
    pub nest_at: Option<NestAt>,
}

/// **Where a skewgaze pair's nest is** (RS-SKEWGAZE, [`crate::skewgaze`]): the crowned
/// vaulttree it is in (its stand id and support face) and the nest's point in the crown, metres
/// `[x, height above the world's floor, z]`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NestAt {
    pub stand: u64,
    pub site: Site,
    pub point: [f64; 3],
}

/// The most eggs or chicks one skewgaze nest record holds (a storage bound: the brood knob,
/// [`crate::skewgaze::SkewgazeConfig::brood`], is capped at it).
pub const CHICK_SLOTS: usize = 4;

/// **One egg or chick in a skewgaze nest** (RS-SKEWGAZE: "one entry per chick in the nest
/// record"): the matter it is made of, its dose, and how long it has gone unfed while hungry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chick {
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
    pub dose: f64,
    pub unfed_s: f64,
}

/// **A nest**: eggs (until `hatched`) or nestlings, `count` of them, holding the matter she paid.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Nest {
    /// The support face it is on: where the young fledge and where a failed brood falls.
    pub site: Site,
    pub count: u32,
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
    /// Seconds since laid.
    pub age_s: f64,
    pub hatched: bool,
    /// Seconds the brood has gone short.
    #[serde(default)]
    pub unfed_s: f64,
    /// The nestlings' growth owed and not yet fed, organic kg: it rises at their growth rate
    /// and is paid only while she is at the nest.
    #[serde(default)]
    pub owed: f64,
    /// She was at the nest at the last nesting step (a new arrival is a visit).
    #[serde(default)]
    pub present: bool,
    /// RS-SKEWGAZE: a skewgaze nest's eggs or chicks, one entry each, the first `count` in use
    /// (all its matter is theirs; `organic`, `mineral` and `energy` above stay 0). Unused for a
    /// bellwing's nest.
    #[serde(default)]
    pub chicks: [Chick; CHICK_SLOTS],
    /// RS-SKEWGAZE: its mother and father (the pair that laid it), for the young's pedigree.
    #[serde(default)]
    pub parents: [u64; 2],
    /// RS-SKEWGAZE: a young of this brood has fledged (a brood that ends with none fledged
    /// failed).
    #[serde(default)]
    pub fledged_any: bool,
}

impl Nest {
    /// Its whole matter: the brood's pooled matter (a bellwing's) and every chick's (a
    /// skewgaze's).
    pub fn total(&self) -> Taken {
        let mut t = Taken { organic: self.organic, mineral: self.mineral, energy: self.energy };
        for c in &self.chicks[..(self.count as usize).min(CHICK_SLOTS)] {
            t.organic += c.organic;
            t.mineral += c.mineral;
            t.energy += c.energy;
        }
        t
    }
}

/// **A body's nesting state** ([`crate::Animal::nesting`]), its own: default for a body of a
/// lineage with no nesting table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NestState {
    pub patch: Option<Patch>,
    pub nest: Option<Nest>,
    /// The tick her last brood began.
    pub last_brood_tick: Option<u64>,
    /// Seconds a ready holder has waited to afford a full brood.
    pub wait_s: f64,
    /// The patch (its holder's id) this body was driven from, and the tick the shun ends.
    pub shun: Option<(u64, u64)>,
    /// Its mother and the tick it fledged (a fledgling); `None` for a body founded or arrived.
    pub fledged: Option<(u64, u64)>,
    /// A male's seat: the holding female (her id) whose patch he is the male of.
    pub seat: Option<u64>,
    /// Its sex as set at arrival (pairs: female and male in turn); `None`, the keyed draw on its
    /// id ([`female`]).
    pub female: Option<bool>,
    /// A resident's chase: the intruder it flies at (its id), and the tick the chase ends.
    pub chase: Option<(u64, u64)>,
    /// A floater's goal, set at each nesting step (BELLWING-LIFE-FIX2): for a female with no
    /// patch the nearest free patch within [`Nesting::seek_m`], for a male with no seat the
    /// nearest held patch with its male seat free; `None` when it has none.
    pub seek: Option<Seek>,
    /// The tick her last brood failed (unfed), while she has not laid since: she may lay again
    /// [`Nesting::retry_s`] after it.
    pub failed_tick: Option<u64>,
    /// RS-SKEWGAZE: a caught rimling carried in the bill to the nest (cargo, counted in its
    /// stored matter: [`NestState::nest_total`]).
    pub bill: Option<crate::pods::Parcel>,
    /// RS-SKEWGAZE: the tick of its last catch (one catch per handling time,
    /// [`crate::skewgaze::SkewgazeConfig::catch_cooldown_s`]).
    pub catch_tick: Option<u64>,
    /// RS-SKEWGAZE: the small animal (its id) it is flying at to take.
    pub strike: Option<u64>,
    /// SKEWGAZE-GLEAN: the pod it is hunting and how it is closing on it (the give-up clock).
    pub glean: Option<Glean>,
    /// SKEWGAZE-GLEAN: pods it gave up on, each with the tick its skip ends (a slot whose end
    /// has passed is free).
    pub skips: [Skip; SKIP_SLOTS],
}

/// The pods a skewgaze remembers giving up on ([`NestState::skips`]).
pub const SKIP_SLOTS: usize = 8;

/// **The pod a skewgaze is hunting** ([`NestState::glean`]): its id, the nearest its mouth has
/// come to it (metres), and the tick it last closed on it (came a bill's reach nearer than
/// that, or into reach).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glean {
    pub pod: u64,
    pub nearest_m: f64,
    pub closed_tick: u64,
}

/// **A pod given up** ([`NestState::skips`]): its id and the tick the skip ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Skip {
    pub pod: u64,
    pub until: u64,
}

/// **A floater's goal** ([`NestState::seek`]): the patch's disc, centre and radius, metres.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seek {
    pub x_m: f64,
    pub z_m: f64,
    pub r_m: f64,
}

impl NestState {
    /// The matter it holds outside its body: its nest's, if any ([`Nest::total`]), and a
    /// skewgaze's bill cargo (RS-SKEWGAZE).
    pub fn nest_total(&self) -> Taken {
        let mut t = self.nest.map_or(Taken::default(), |n| n.total());
        if let Some(b) = self.bill {
            t.organic += b.organic;
            t.mineral += b.mineral;
            t.energy += b.energy;
        }
        t
    }
}

/// **The nesting books** ([`crate::FaunaLedger::nesting`]), cumulative counts and matter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NestBooks {
    pub claims: u64,
    pub patches_lost: u64,
    /// Male seats taken.
    pub seats_taken: u64,
    pub broods: u64,
    pub eggs: u64,
    pub hatched: u64,
    pub fledged: u64,
    pub failed_unfed: u64,
    pub failed_mother: u64,
    /// Visits a mother made to her nestlings (arrivals at the nest), and the steps she fed them.
    pub visits: u64,
    pub feeds: u64,
    /// Young lost in failed broods (eggs or nestlings).
    pub young_lost: u64,
    /// Organic matter paid into nests (eggs and feeding), and out as fledglings and failures.
    pub paid_organic: f64,
    pub fledged_organic: f64,
    pub failed_organic: f64,
    /// Territory: chases a resident flew, sips they broke, sips a shunning body passed up.
    pub chases: u64,
    pub sips_broken: u64,
    pub sips_shunned: u64,
    /// Deaths of the nesting lineage by who died: floaters (a female with no patch, a male with
    /// no seat) starved or otherwise, residents starved or otherwise.
    pub floater_starved: u64,
    pub floater_died_other: u64,
    pub resident_starved: u64,
    pub resident_died_other: u64,
}

/// One flowering unit: where it is, and a stand's support face (a nest site).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Unit {
    pub(crate) x_m: f64,
    pub(crate) z_m: f64,
    pub(crate) stand: Option<Site>,
}

/// **A bucket grid over the world's floor** in metres, for the units' and the claims' radius
/// lookups. Its cells tile each axis exactly (`nx` cells of `width_m / nx`, `nz` of
/// `depth_m / nz`, each at most the asked size), so a cell index stepped through [`Wrap`]
/// lands where the place it stands for lands: across the `x` seam always and across the `z`
/// seam on a torus. (Cells of the asked size left a part-cell at each axis's end, and a
/// wrapped index then skipped the row just short of the seam.)
#[derive(Clone, Copy, Debug)]
struct Grid {
    cell_x: f64,
    cell_z: f64,
    /// The cells' own extent and topology (`width = nx`, `depth = nz`).
    cells: Wrap,
    /// The world in metres, for canonicalising a place.
    ring: WrapM,
}

impl Default for Grid {
    fn default() -> Grid {
        Grid { cell_x: 1.0, cell_z: 1.0, cells: Wrap::ring(1, 1), ring: Wrap::ring(1, 1).metres(1.0) }
    }
}

impl Grid {
    /// The grid on `c`'s world with cells of at most `cell_m` a side.
    fn of(c: &cubarium_voxel::Config, cell_m: f64) -> Grid {
        let (w_m, d_m) = (f64::from(c.width) * c.voxel_m, f64::from(c.depth) * c.voxel_m);
        let nx = ((w_m / cell_m).ceil() as u32).max(1);
        let nz = ((d_m / cell_m).ceil() as u32).max(1);
        Grid {
            cell_x: w_m / f64::from(nx),
            cell_z: d_m / f64::from(nz),
            cells: Wrap { width: nx, depth: nz, wrap_z: c.topology.wraps_z() },
            ring: c.wrap_m(),
        }
    }

    fn len(&self) -> usize {
        self.cells.columns()
    }

    /// The cell holding `(x, z)` (canonicalised first), or `None` off a ring's front or back.
    fn cell_of(&self, x: f64, z: f64) -> Option<(i64, i64)> {
        let (x, z) = self.ring.canon(x, z)?;
        let (last_x, last_z) = (i64::from(self.cells.width) - 1, i64::from(self.cells.depth) - 1);
        // The `min`s only hold a place a rounding short of the far edge inside the last cell.
        Some((((x / self.cell_x).floor() as i64).min(last_x), ((z / self.cell_z).floor() as i64).min(last_z)))
    }

    /// Cells a radius `r` reaches on each axis.
    fn reach(&self, r: f64) -> (i64, i64) {
        ((r / self.cell_x).ceil().max(1.0) as i64, (r / self.cell_z).ceil().max(1.0) as i64)
    }

    /// The index of cell `(cx, cz)` stepped onto the grid, `None` past a ring's wall.
    fn index(&self, cx: i64, cz: i64) -> Option<usize> {
        let (x, z) = self.cells.col(cx, cz)?;
        Some(z as usize * self.cells.width as usize + x as usize)
    }

    /// Each distinct cell within `r` of `(x, z)`, once.
    fn around(&self, x: f64, z: f64, r: f64, out: &mut Vec<usize>) {
        out.clear();
        let Some((cx, cz)) = self.cell_of(x, z) else { return };
        let (rx, rz) = self.reach(r);
        for dz in -rz..=rz {
            for dx in -rx..=rx {
                if let Some(i) = self.index(cx + dx, cz + dz) {
                    if !out.contains(&i) {
                        out.push(i);
                    }
                }
            }
        }
    }
}

/// **The flowering units** and a grid of them for a radius query: every stand of a nectar
/// species in its flowering phase or holding nectar, and every latticevine bloom with a face in
/// flower (one unit per bloom, at its name face). In stand order, then bloom order.
pub(crate) struct Units {
    pub(crate) list: Vec<Unit>,
    grid: Grid,
    cells: Vec<Vec<u32>>,
}

/// The flowering units of the plants as they stand.
pub(crate) fn units(view: &VoxelView<'_>, fv: &FloraView<'_>, cell_m: f64) -> Units {
    units_on(view, fv, cell_m, 1)
}

/// Stands, or flowering faces, per pool job of [`units_on`], at least (a cost shape, not a knob).
const UNIT_READS_PER_JOB: usize = 8_192;

/// [`units`] read on `threads` of the pool (BIRTH-HITCHES): runs of the stands, and of the
/// flowering faces, each read by one job, joined in run order, so the stands' units come in stand
/// order as one scan gives them; the blooms are sorted and deduplicated, the order the ordered
/// set gave.
pub(crate) fn units_on(view: &VoxelView<'_>, fv: &FloraView<'_>, cell_m: f64, threads: usize) -> Units {
    units_split(view, fv, cell_m, threads, UNIT_READS_PER_JOB)
}

/// [`units_on`] with at least `per_job` stands, or flowering faces, a job.
fn units_split(view: &VoxelView<'_>, fv: &FloraView<'_>, cell_m: f64, threads: usize, per_job: usize) -> Units {
    let v = view.config.voxel_m;
    let stands = fv.stands;
    let config = fv.config;
    let jobs: Vec<crate::par::Job<'_, Vec<Unit>>> = crate::par::ranges(stands.len(), threads, per_job)
        .into_iter()
        .map(|run| -> crate::par::Job<'_, Vec<Unit>> {
            Box::new(move || {
                let mut list = Vec::new();
                for s in stands.range(run) {
                    let sc = config.species(s.species);
                    if !(sc.nectar_per_s > 0.0) {
                        continue;
                    }
                    if s.crop.phase == CropPhase::Flower || s.nectar > 0.0 {
                        list.push(Unit { x_m: (f64::from(s.site.x) + 0.5) * v, z_m: (f64::from(s.site.z) + 0.5) * v, stand: Some(s.site) });
                    }
                }
                list
            })
        })
        .collect();
    let mut list: Vec<Unit> = crate::par::run(threads, jobs).into_iter().flatten().collect();
    if fv.cover.face_count() > 0 {
        let cover = fv.cover;
        let flowering: Vec<cubarium_voxel_flora::Face> =
            cover.flower_phase_in_slots().filter(|(_, c)| c.spur == SpurPhase::Flower).map(|(_, c)| c.face).collect();
        let flowering = &flowering;
        let jobs: Vec<crate::par::Job<'_, Vec<cubarium_voxel_flora::Face>>> = crate::par::ranges(flowering.len(), threads, per_job)
            .into_iter()
            .map(|run| -> crate::par::Job<'_, Vec<cubarium_voxel_flora::Face>> { Box::new(move || flowering[run].iter().map(|&f| cover.bloom_of(f)).collect()) })
            .collect();
        let mut blooms: Vec<cubarium_voxel_flora::Face> = crate::par::run(threads, jobs).into_iter().flatten().collect();
        blooms.sort_unstable();
        blooms.dedup();
        for b in blooms {
            list.push(Unit { x_m: (f64::from(b.x) + 0.5) * v, z_m: (f64::from(b.z) + 0.5) * v, stand: None });
        }
    }
    Units::of(view, list, cell_m)
}

impl Units {
    pub(crate) fn of(view: &VoxelView<'_>, list: Vec<Unit>, cell_m: f64) -> Units {
        let c = view.config;
        let (w_m, d_m) = (f64::from(c.width) * c.voxel_m, f64::from(c.depth) * c.voxel_m);
        let cell_m = if cell_m.is_finite() && cell_m > 0.0 { cell_m } else { w_m.max(d_m).max(1.0) };
        let grid = Grid::of(c, cell_m);
        let mut cells = vec![Vec::new(); grid.len()];
        for (k, u) in list.iter().enumerate() {
            // A unit stands on a column of the world, so it always has a cell.
            if let Some(i) = grid.cell_of(u.x_m, u.z_m).and_then(|(cx, cz)| grid.index(cx, cz)) {
                cells[i].push(k as u32);
            }
        }
        Units { list, grid, cells }
    }

    /// The distances to every unit within `r` of `(x, z)`, `r` at most the cell size.
    pub(crate) fn within(&self, x: f64, z: f64, r: f64, out: &mut Vec<f64>) {
        out.clear();
        let mut around = Vec::new();
        self.grid.around(x, z, r, &mut around);
        for cell in around {
            for &k in &self.cells[cell] {
                let u = &self.list[k as usize];
                let d = self.grid.ring.dist2((x, z), (u.x_m, u.z_m)).sqrt();
                if d <= r {
                    out.push(d);
                }
            }
        }
    }

    /// The radius of the smallest disc round `(x, z)` holding `k` units, if it is at most `r`.
    pub(crate) fn kth_within(&self, x: f64, z: f64, k: usize, r: f64, scratch: &mut Vec<f64>) -> Option<f64> {
        self.within(x, z, r, scratch);
        if k == 0 || scratch.len() < k {
            return None;
        }
        let (_, d, _) = scratch.select_nth_unstable_by(k - 1, |a, b| a.total_cmp(b));
        Some(*d)
    }

    /// Units within `r` of `(x, z)`.
    pub(crate) fn count_within(&self, x: f64, z: f64, r: f64, scratch: &mut Vec<f64>) -> usize {
        self.within(x, z, r, scratch);
        scratch.len()
    }

    /// The stand unit nearest `(x, z)` within `r`.
    pub(crate) fn nearest_stand(&self, x: f64, z: f64, r: f64) -> Option<Site> {
        self.list
            .iter()
            .filter_map(|u| u.stand.map(|s| (self.grid.ring.dist2((x, z), (u.x_m, u.z_m)), s)))
            .filter(|(d2, _)| *d2 <= r * r)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, s)| s)
    }
}

/// One claim in the map: its holder and disc.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Disc {
    pub owner: u64,
    /// The patch's male, if the seat is taken.
    pub male: Option<u64>,
    pub x_m: f64,
    pub z_m: f64,
    pub r_m: f64,
}

/// **The claim map** ([`crate::FaunaCore`]'s, not saved: rebuilt from the holders' own
/// [`Patch`]es at each nesting step and after a load): the discs, and a grid of them so a sip's
/// lookup ([`ClaimMap::at`]) reads a cell, never the bodies.
#[derive(Clone, Debug, Default)]
pub struct ClaimMap {
    discs: Vec<Disc>,
    grid: Grid,
    cells: Vec<Vec<u32>>,
    ring: Option<WrapM>,
    /// The tick it was built at (a map never built reads empty).
    pub built: Option<u64>,
}

impl ClaimMap {
    /// The map of `discs` on `view`'s world.
    pub fn of(view: &VoxelView<'_>, discs: Vec<Disc>, tick: u64) -> ClaimMap {
        let c = view.config;
        let cell_m = discs.iter().map(|d| d.r_m).fold(1.0f64, f64::max);
        let grid = Grid::of(c, cell_m);
        let mut cells = vec![Vec::new(); grid.len()];
        let mut around = Vec::new();
        for (k, d) in discs.iter().enumerate() {
            // Every cell the disc's box touches, across the seams.
            grid.around(d.x_m, d.z_m, d.r_m, &mut around);
            for &i in &around {
                cells[i].push(k as u32);
            }
        }
        ClaimMap { discs, grid, cells, ring: Some(c.wrap_m()), built: Some(tick) }
    }

    /// The claim covering `(x, z)`, if any (claims never overlap).
    pub fn at(&self, x: f64, z: f64) -> Option<Disc> {
        let ring = self.ring?;
        let (cx, cz) = self.grid.cell_of(x, z)?;
        let cell = self.cells.get(self.grid.index(cx, cz)?)?;
        cell.iter()
            .map(|&k| self.discs[k as usize])
            .find(|d| ring.dist2((x, z), (d.x_m, d.z_m)) <= d.r_m * d.r_m)
    }

    pub fn discs(&self) -> &[Disc] {
        &self.discs
    }
}

/// **The claim maps, one per nesting lineage** (RS-SEAMS; plan §2 "Skewgaze": one lineage's
/// disc never blocks another's, so a skewgaze ground never closes a bellwing's flowers): each
/// lineage's [`ClaimMap`] by [`Founder::index`], an empty map for a lineage that holds none.
#[derive(Clone, Debug, Default)]
pub struct ClaimMaps {
    maps: [ClaimMap; Founder::COUNT],
}

impl ClaimMaps {
    /// The claims `lineage` holds.
    pub fn of(&self, lineage: Founder) -> &ClaimMap {
        &self.maps[lineage.index()]
    }

    /// Put `map` in as `lineage`'s claims, leaving every other lineage's.
    pub fn set(&mut self, lineage: Founder, map: ClaimMap) {
        self.maps[lineage.index()] = map;
    }
}

/// What a sip inside a claim meets ([`intrusion`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Intrusion {
    /// Not in another's claim, or tolerated there: the sip goes on.
    Free,
    /// In a patch this body shuns: it does not sip.
    Shunned,
    /// The holder (its id) senses it and chases it off: the sip is broken.
    Chased(u64),
}

/// **A sip at `(x, z)` by `me`** against the claim map: its own patch (as female or male), an
/// unclaimed flower, the residents' own fledgling inside the grace time, a male at a patch whose
/// male seat is free (he takes it at the next step), or residents asleep or out of sense are
/// free; a patch it shuns is passed up; else the nearest resident that senses it chases it.
/// `body_of` finds a body by id in the frozen or live roster.
pub(crate) fn intrusion<'a>(
    table: &Nesting,
    claims: &ClaimMap,
    me: &Animal,
    x: f64,
    z: f64,
    tick: u64,
    ring: cubarium_voxel::WrapM,
    body_of: impl Fn(u64) -> Option<&'a Animal>,
) -> Intrusion {
    let Some(d) = claims.at(x, z) else { return Intrusion::Free };
    if d.owner == me.id || d.male == Some(me.id) {
        return Intrusion::Free;
    }
    if !female(me) && d.male.is_none() && me.nesting.seat.is_none() {
        return Intrusion::Free;
    }
    if let Some((mother, at)) = me.nesting.fledged
        && mother == d.owner
        && (tick.saturating_sub(at) as f64) * DT < table.young_grace_s
    {
        return Intrusion::Free;
    }
    if me.nesting.shun.is_some_and(|(h, until)| h == d.owner && tick < until) {
        return Intrusion::Shunned;
    }
    let sense2 = table.chase_sense_m * table.chase_sense_m;
    let senses = |r: &Animal| r.state != crate::State::Asleep && ring.dist2((r.pose.x, r.pose.z), (me.pose.x, me.pose.z)) <= sense2;
    let female = body_of(d.owner).filter(|h| h.nesting.patch.is_some());
    let male = d.male.and_then(&body_of).filter(|m| m.nesting.seat == Some(d.owner));
    let mut best: Option<(f64, u64)> = None;
    for r in [female, male].into_iter().flatten() {
        if senses(r) {
            let d2 = ring.dist2((r.pose.x, r.pose.z), (me.pose.x, me.pose.z));
            if best.is_none_or(|b| d2 < b.0) {
                best = Some((d2, r.id));
            }
        }
    }
    match best {
        Some((_, chaser)) => Intrusion::Chased(chaser),
        None => Intrusion::Free,
    }
}

/// A body inside a patch it shuns: the claim's centre, to fly away from.
pub(crate) fn shunned_here(claims: &ClaimMap, me: &Animal, tick: u64) -> Option<(f64, f64)> {
    let (h, until) = me.nesting.shun?;
    if tick >= until {
        return None;
    }
    let d = claims.at(me.pose.x, me.pose.z)?;
    (d.owner == h).then_some((d.x_m, d.z_m))
}

/// The ledger side of a failed brood: its matter to the litter at the nest.
fn fail(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, nest: Nest, mother: bool) {
    let t = nest.total();
    let l = fauna.ledger_mut();
    l.book_deposit(flora, nest.site, DepositKind::Litter, t);
    l.nesting.failed_organic += t.organic;
    l.nesting.young_lost += u64::from(nest.count);
    if mother {
        l.nesting.failed_mother += 1;
    } else {
        l.nesting.failed_unfed += 1;
    }
}

/// **A death's books** (the death paths call it with the cause): a floater's or a resident's.
pub(crate) fn book_death(fauna: &mut crate::live::Cx<'_>, j: usize, cause: crate::Departure) {
    let a = fauna.animals[j];
    let Some(f) = a.founder else { return };
    if fauna.config.founder(f).nest.is_none() || !cause.is_death() {
        return;
    }
    let resident = a.nesting.patch.is_some() || a.nesting.seat.is_some();
    let starved = cause == crate::Departure::Starved;
    let l = &mut fauna.ledger_mut().nesting;
    match (resident, starved) {
        (false, true) => l.floater_starved += 1,
        (false, false) => l.floater_died_other += 1,
        (true, true) => l.resident_starved += 1,
        (true, false) => l.resident_died_other += 1,
    }
}

/// **A dying mother's nest fails** (the death paths call it before the corpse is weighed): its
/// eggs or nestlings fall to the litter at the nest, not with her corpse.
pub(crate) fn lose_nest(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, j: usize) {
    // RS-SKEWGAZE: a skewgaze's cargo falls where it died; a widowed mate takes its ground and
    // nest; with no mate left, the nest fails at the nest ([`crate::skewgaze::on_death`]).
    if fauna.animals[j].founder == Some(Founder::Skewgaze) {
        crate::skewgaze::on_death(fauna, flora, j);
        return;
    }
    if let Some(nest) = fauna.animals[j].nesting.nest.take() {
        fail(fauna, flora, nest, true);
    }
}

/// **The nesting step** (in the births' serial lane, every [`Nesting::step_s`]): the claim map
/// rebuilt, each holder's patch kept or lost, each patchless female's claim proposed against the
/// frozen map and resolved in id order, each holder's laying, each nest's incubation, feeding,
/// failure and fledging. Fledglings go into `newborns`.
pub(crate) fn step(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora, newborns: &mut Vec<Animal>) {
    // RS-SKEWGAZE: the skewgaze's pairs, grounds and nests, on their own clock.
    cubarium_voxel::voxel_spot!("nesting.skewgaze", { crate::skewgaze::step(fauna, view, flora, newborns) });
    let tick = fauna.tick;
    // One table per lineage that nests; the bellwing's in practice.
    let lineages: Vec<(Founder, Nesting)> =
        Founder::ALL.iter().filter_map(|&f| fauna.config.founder(f).nest.map(|t| (f, t))).collect();
    if lineages.is_empty() {
        return;
    }
    let ring = view.config.wrap_m();
    let v = view.config.voxel_m;
    for (lineage, t) in lineages {
        let every = t.step_ticks();
        if !cubarium_voxel::cadence::on_phase(tick, every, NEST_PHASE) {
            continue;
        }
        let dt = every as f64 * DT;
        let members: Vec<usize> = (0..fauna.animals.len()).filter(|&i| fauna.animals[i].founder == Some(lineage)).collect();
        if members.is_empty() {
            continue;
        }
        let fv = flora.view();
        let threads = fauna.pool_threads.max(1);
        let u = cubarium_voxel::voxel_spot!("nesting.units", { units_on(view, &fv, t.patch_radius_m, threads) });
        let mut scratch = Vec::new();
        let k = t.patch_units.ceil().max(1.0) as usize;
        // The frozen claims at the step's start.
        let mut discs: Vec<Disc> = members
            .iter()
            .filter_map(|&i| {
                let a = &fauna.animals[i];
                a.nesting.patch.map(|p| Disc { owner: a.id, male: p.male, x_m: p.x_m, z_m: p.z_m, r_m: p.r_m })
            })
            .collect();
        // 0. The seats: a resident whose partner is gone, or no longer names it, is alone.
        let alive = |fauna: &crate::live::Cx<'_>, id: u64| members.iter().map(|&j| &fauna.animals[j]).find(|o| o.id == id).copied();
        for &i in &members {
            let me = fauna.animals[i];
            if let Some(p) = me.nesting.patch
                && let Some(m) = p.male
                && alive(fauna, m).is_none_or(|o| o.nesting.seat != Some(me.id))
            {
                fauna.animals[i].nesting.patch = Some(Patch { male: None, ..p });
            }
            if let Some(f) = me.nesting.seat
                && alive(fauna, f).is_none_or(|o| o.nesting.patch.is_none_or(|p| p.male != Some(me.id)))
            {
                fauna.animals[i].nesting.seat = None;
            }
        }
        // 1. Holders keep or lose their patches.
        for &i in &members {
            let Some(mut p) = fauna.animals[i].nesting.patch else { continue };
            let n = u.count_within(p.x_m, p.z_m, p.r_m, &mut scratch) as f64;
            p.low_s = if n < t.keep_units { p.low_s + dt } else { 0.0 };
            if p.low_s >= t.patch_grace_s {
                let id = fauna.animals[i].id;
                fauna.animals[i].nesting.patch = None;
                if let Some(m) = p.male
                    && let Some(&j) = members.iter().find(|&&j| fauna.animals[j].id == m)
                {
                    fauna.animals[j].nesting.seat = None;
                }
                discs.retain(|d| d.owner != id);
                fauna.ledger_mut().nesting.patches_lost += 1;
            } else {
                fauna.animals[i].nesting.patch = Some(p);
            }
        }
        // 2. Claims: each patchless female's proposal, read against the frozen discs, then
        // resolved in id order against the discs accepted so far. Her proposal is the disc
        // round where she is; failing that, inside the free patch she flew to (her
        // [`NestState::seek`]), that patch's disc as the flowers stand now.
        let mut proposals: Vec<(usize, Disc)> = Vec::new();
        for &i in &members {
            let a = &fauna.animals[i];
            if a.nesting.patch.is_some() || !female(a) {
                continue;
            }
            let here = u
                .kth_within(a.pose.x, a.pose.z, k, t.patch_radius_m, &mut scratch)
                .map(|r| Disc { owner: a.id, male: None, x_m: a.pose.x, z_m: a.pose.z, r_m: r })
                .filter(|d| fits(&discs, d, ring));
            let there = match (here, a.nesting.seek) {
                (None, Some(s)) if ring.dist2((a.pose.x, a.pose.z), (s.x_m, s.z_m)) <= s.r_m * s.r_m => u
                    .kth_within(s.x_m, s.z_m, k, t.patch_radius_m, &mut scratch)
                    .map(|r| Disc { owner: a.id, male: None, x_m: s.x_m, z_m: s.z_m, r_m: r })
                    .filter(|d| fits(&discs, d, ring)),
                _ => None,
            };
            if let Some(d) = here.or(there) {
                proposals.push((i, d));
            }
        }
        for (i, d) in proposals {
            if !fits(&discs, &d, ring) {
                continue;
            }
            discs.push(d);
            let a = &mut fauna.animals[i];
            a.nesting.patch = Some(Patch { x_m: d.x_m, z_m: d.z_m, r_m: d.r_m, low_s: 0.0, male: None, nest_at: None });
            a.nesting.wait_s = 0.0;
            fauna.ledger_mut().nesting.claims += 1;
        }
        // 2b. Males with no seat take the free male seat of the held patch they are in, in id
        // order: one male a patch, one patch a male.
        for &i in &members {
            let me = fauna.animals[i];
            if female(&me) || me.nesting.seat.is_some() {
                continue;
            }
            let Some(k) = discs.iter().position(|d| d.male.is_none() && ring.dist2((me.pose.x, me.pose.z), (d.x_m, d.z_m)) <= d.r_m * d.r_m) else {
                continue;
            };
            let owner = discs[k].owner;
            let Some(&j) = members.iter().find(|&&j| fauna.animals[j].id == owner) else { continue };
            let Some(p) = fauna.animals[j].nesting.patch else { continue };
            discs[k].male = Some(me.id);
            fauna.animals[j].nesting.patch = Some(Patch { male: Some(me.id), ..p });
            fauna.animals[i].nesting.seat = Some(owner);
            fauna.animals[i].nesting.shun = None;
            fauna.ledger_mut().nesting.seats_taken += 1;
        }
        // 2c. Seeking (BELLWING-LIFE-FIX2): each floater's goal for its steering, from the
        // patches as this step leaves them. A female with no patch: the nearest free patch
        // within `seek_m` (the free patches the flowers hold beside every claim, [`free_discs`];
        // a free patch has no holder, so none is shunned). A male with no seat: the nearest
        // held patch with its male seat free within `seek_m`, not one he shuns. A holder or a
        // seated male seeks nothing (a lone female is not driven off her patch to look).
        let free = if members.iter().any(|&i| female(&fauna.animals[i]) && fauna.animals[i].nesting.patch.is_none()) {
            cubarium_voxel::voxel_spot!("nesting.free", { free_discs_on(&u, &t, &discs, ring, threads) })
        } else {
            Vec::new()
        };
        let reach2 = t.seek_m.max(0.0) * t.seek_m.max(0.0);
        for &i in &members {
            let a = &fauna.animals[i];
            let at = (a.pose.x, a.pose.z);
            let nearest = |d: &&Disc| ring.dist2(at, (d.x_m, d.z_m));
            let goal = if female(a) {
                if a.nesting.patch.is_some() { None } else { free.iter().filter(|d| nearest(d) <= reach2).min_by(|p, q| nearest(p).total_cmp(&nearest(q))) }
            } else if a.nesting.seat.is_some() {
                None
            } else {
                let shuns = |d: &Disc| a.nesting.shun.is_some_and(|(h, until)| h == d.owner && tick < until);
                discs.iter().filter(|d| d.male.is_none() && !shuns(d) && nearest(d) <= reach2).min_by(|p, q| nearest(p).total_cmp(&nearest(q)))
            };
            fauna.animals[i].nesting.seek = goal.map(|d| Seek { x_m: d.x_m, z_m: d.z_m, r_m: d.r_m });
        }
        fauna.claims.set(lineage, ClaimMap::of(view, discs, tick));
        // 3. Laying, and 4. the nests.
        let interval = cubarium_voxel::ticks_at_least_one(t.brood_interval_s.max(DT));
        let retry = cubarium_voxel::ticks_at_least_one(t.retry_s.max(DT));
        for &i in &members {
            let sc = crate::body::effective_config(&fauna.config, &fauna.animals[i]);
            let egg = t.egg_fraction * sc.body_max;
            let floor = t.feed_floor * sc.reserve_of(fauna.animals[i].body);
            if fauna.animals[i].nesting.nest.is_none()
                && let Some(p) = fauna.animals[i].nesting.patch
                && (!t.brood_needs_male || p.male.is_some())
                && match fauna.animals[i].nesting.failed_tick {
                    // After a failed brood, a short wait; after one that fledged, the interval.
                    Some(f) => tick.saturating_sub(f) >= retry,
                    None => fauna.animals[i].nesting.last_brood_tick.is_none_or(|b| tick.saturating_sub(b) >= interval),
                }
                && egg > 0.0
            {
                let afford = ((fauna.animals[i].reserve - floor) / egg).floor().max(0.0) as u32;
                let lay = if afford >= t.brood_well_fed {
                    t.brood_well_fed
                } else {
                    fauna.animals[i].nesting.wait_s += dt;
                    if fauna.animals[i].nesting.wait_s >= t.lay_wait_s && afford >= t.brood_lean.max(1) { t.brood_lean.max(1) } else { 0 }
                };
                if lay > 0 {
                    let site = u.nearest_stand(p.x_m, p.z_m, p.r_m).unwrap_or(fauna.animals[i].site);
                    let a = &mut fauna.animals[i];
                    let paid = crate::step::take_from_reserve(a, f64::from(lay) * egg);
                    a.reproduction.given += paid.organic;
                    a.nesting.nest = Some(Nest {
                        site,
                        count: lay,
                        organic: paid.organic,
                        mineral: paid.mineral,
                        energy: paid.energy,
                        age_s: 0.0,
                        hatched: false,
                        unfed_s: 0.0,
                        owed: 0.0,
                        present: false,
                        chicks: Default::default(),
                        parents: [0; 2],
                        fledged_any: false,
                    });
                    a.nesting.last_brood_tick = Some(tick);
                    a.nesting.failed_tick = None;
                    a.nesting.wait_s = 0.0;
                    let l = fauna.ledger_mut();
                    l.nesting.broods += 1;
                    l.nesting.eggs += u64::from(lay);
                    l.nesting.paid_organic += paid.organic;
                    continue;
                }
            }
            let Some(mut nest) = fauna.animals[i].nesting.nest else { continue };
            nest.age_s += dt;
            if !nest.hatched {
                if nest.age_s >= t.incubation_s {
                    nest.hatched = true;
                    fauna.ledger_mut().nesting.hatched += u64::from(nest.count);
                }
                fauna.animals[i].nesting.nest = Some(nest);
                continue;
            }
            // The nestlings are owed their growth as it falls due; she pays it only while she is
            // at the nest (BELLWING-LIFE-FIX: "the mother feeds the nest by being there").
            let (target, rate) = brood_growth(&t, &nest, sc.body_max);
            let due = (rate * dt).min((target - nest.organic).max(0.0));
            nest.owed = (nest.owed + rate * dt).min((target - nest.organic).max(0.0));
            let here = at_nest(&fauna.animals[i], &nest, &t, v, ring);
            if here && !nest.present {
                fauna.ledger_mut().nesting.visits += 1;
            }
            nest.present = here;
            let owed = nest.owed;
            let can = if here { (fauna.animals[i].reserve - floor).max(0.0) } else { 0.0 };
            let paid = crate::step::take_from_reserve(&mut fauna.animals[i], owed.min(can));
            nest.organic += paid.organic;
            nest.mineral += paid.mineral;
            nest.energy += paid.energy;
            nest.owed = (owed - paid.organic).max(0.0);
            fauna.animals[i].reproduction.given += paid.organic;
            let l = fauna.ledger_mut();
            l.nesting.paid_organic += paid.organic;
            if paid.organic > 0.0 {
                l.nesting.feeds += 1;
            }
            // BELLWING-LIFE-FIX2: the young grow as fast as she feeds them (they fledge when they
            // reach their matter, later when fed less), and go hungry only on a step she brings
            // less than `feed_short_share` of the growth that fell due in it. (Against the whole
            // backlog, a mother feeding at the nest every step but at under the schedule's rate
            // ran the unfed clock once the backlog passed four steps' pay: r2's one brood.)
            if paid.organic > 0.0 && paid.organic >= t.feed_short_share * due * (1.0 - 1e-9) {
                nest.unfed_s = 0.0;
            } else {
                nest.unfed_s += dt;
            }
            if nest.unfed_s >= t.brood_starve_s {
                fauna.animals[i].nesting.nest = None;
                fauna.animals[i].nesting.failed_tick = Some(tick);
                fail(fauna, flora, nest, false);
                continue;
            }
            if nest.organic >= target * (1.0 - 1e-9) {
                fauna.animals[i].nesting.nest = None;
                fledge(fauna, lineage, &t, i, nest, sc.body_min, v, newborns);
                continue;
            }
            fauna.animals[i].nesting.nest = Some(nest);
        }
    }
}

/// A brood's fledging matter (all its young at [`Nesting::fledge_fraction`] of `body_max`) and
/// the rate its growth falls due, kg a second (egg to fledging over [`Nesting::nestling_s`]).
fn brood_growth(t: &Nesting, nest: &Nest, body_max: f64) -> (f64, f64) {
    let n = f64::from(nest.count.max(1));
    let target = n * t.fledge_fraction * body_max;
    let rate = n * ((t.fledge_fraction - t.egg_fraction).max(0.0) * body_max) / t.nestling_s.max(DT);
    (target, rate)
}

/// Whether `a` is at `nest`: within [`Nesting::feed_m`] of its plant, level distance.
fn at_nest(a: &Animal, nest: &Nest, t: &Nesting, voxel_m: f64, ring: cubarium_voxel::WrapM) -> bool {
    let p = crate::Pose::at_site(nest.site, voxel_m);
    ring.dist2((a.pose.x, a.pose.z), (p.x, p.z)) <= t.feed_m * t.feed_m
}

/// The phase the nesting clock runs on (off the larva and colony phase, 0).
pub(crate) const NEST_PHASE: u64 = 11;

/// Whether disc `d` keeps clear of every disc in `discs`.
fn fits(discs: &[Disc], d: &Disc, ring: cubarium_voxel::WrapM) -> bool {
    discs.iter().all(|o| {
        let gap = o.r_m + d.r_m;
        ring.dist2((o.x_m, o.z_m), (d.x_m, d.z_m)) >= gap * gap
    })
}

/// The young fledge at the nest: `count` bodies sharing its matter exactly.
#[allow(clippy::too_many_arguments)]
fn fledge(fauna: &mut crate::live::Cx<'_>, lineage: Founder, t: &Nesting, i: usize, nest: Nest, body_min: f64, v: f64, newborns: &mut Vec<Animal>) {
    let mother = fauna.animals[i].id;
    let dials = Some(fauna.animals[i].temperament);
    let lifespan = fauna.config.founder(lineage).core.lifespan_median_s;
    let n = nest.count.max(1);
    let (mut lo, mut lm, mut le) = (nest.organic, nest.mineral, nest.energy);
    for k in 0..n {
        let last = k + 1 == n;
        let share = 1.0 / f64::from(n);
        let (o, m, e) = if last { (lo, lm, le) } else { (nest.organic * share, nest.mineral * share, nest.energy * share) };
        lo -= o;
        lm -= m;
        le -= e;
        let body = (t.fledge_body_share * o).max(body_min).min(o);
        let pose = crate::Pose::at_site(nest.site, v);
        let mut young = crate::step::newborn(fauna, (crate::Species::Frondgrazer, Some(lineage)), (nest.site, pose), body, Taken { organic: o, mineral: m, energy: e }, lifespan, dials);
        young.nesting.fledged = Some((mother, fauna.tick));
        newborns.push(young);
    }
    let l = fauna.ledger_mut();
    l.nesting.fledged += u64::from(n);
    l.nesting.fledged_organic += nest.organic;
}

/// **Free patches**: how many more claims the flowers as they stand would hold, beside the
/// claims in `held` (a greedy pass in unit order: a unit's disc of the `patch_units` nearest
/// units, within `patch_radius_m` and clear of every claim so far). What the arrival check reads
/// for a nesting lineage.
pub fn free_patches(view: &VoxelView<'_>, fv: &FloraView<'_>, t: &Nesting, held: &[Disc]) -> usize {
    let u = units(view, fv, t.patch_radius_m);
    free_discs(&u, t, held, view.config.wrap_m()).len()
}

/// **The free patches' discs** in `u` beside the claims in `held` (the greedy pass of
/// [`free_patches`]; owner `u64::MAX`, no male): what a female with no patch seeks.
pub(crate) fn free_discs(u: &Units, t: &Nesting, held: &[Disc], ring: cubarium_voxel::WrapM) -> Vec<Disc> {
    let k = t.patch_units.ceil().max(1.0) as usize;
    let mut scratch = Vec::new();
    free_discs_by(u, held, ring, |_, unit| u.kth_within(unit.x_m, unit.z_m, k, t.patch_radius_m, &mut scratch))
}

/// Units per pool job of [`free_discs_on`]'s radii, at least (a cost shape, not a knob).
const UNITS_PER_JOB: usize = 64;
/// Pool jobs of [`free_discs_on`]'s radii a thread, at most: the units come in stand order, so a
/// run is a strip of the world and the strips' flowers are uneven; smaller runs even the load.
const RADII_JOBS_PER_THREAD: usize = 4;

/// [`free_discs`] with every unit's disc radius read first, on `threads` of the pool (BIRTH-HITCHES:
/// the radii were most of the nesting step's cost on the world in play). A unit's radius reads
/// the units alone, never the claims, so reading it ahead for every unit, in any split, gives
/// each unit the radius the greedy pass would have read; the pass itself stays in unit order.
/// With one thread, [`free_discs`] itself (radii read only where the pass needs them).
pub(crate) fn free_discs_on(u: &Units, t: &Nesting, held: &[Disc], ring: cubarium_voxel::WrapM, threads: usize) -> Vec<Disc> {
    free_discs_split(u, t, held, ring, threads, UNITS_PER_JOB)
}

/// [`free_discs_on`] with at least `per_job` units a job.
fn free_discs_split(u: &Units, t: &Nesting, held: &[Disc], ring: cubarium_voxel::WrapM, threads: usize, per_job: usize) -> Vec<Disc> {
    let runs = crate::par::ranges(u.list.len(), threads * RADII_JOBS_PER_THREAD, per_job);
    if threads <= 1 || runs.len() <= 1 {
        return free_discs(u, t, held, ring);
    }
    let radii = unit_radii(u, t, held, ring, runs, threads);
    free_discs_by(u, held, ring, |i, _| radii[i])
}

/// Each unit's disc radius in `runs` of the units ([`Units::kth_within`]), in unit order; `None`
/// for a unit inside a `held` disc, which the greedy pass passes over before it asks.
fn unit_radii(u: &Units, t: &Nesting, held: &[Disc], ring: cubarium_voxel::WrapM, runs: Vec<std::ops::Range<usize>>, threads: usize) -> Vec<Option<f64>> {
    let k = t.patch_units.ceil().max(1.0) as usize;
    let r = t.patch_radius_m;
    let jobs: Vec<crate::par::Job<'_, Vec<Option<f64>>>> = runs
        .into_iter()
        .map(|run| -> crate::par::Job<'_, Vec<Option<f64>>> {
            Box::new(move || {
                let mut scratch = Vec::new();
                u.list[run]
                    .iter()
                    .map(|unit| {
                        if held.iter().any(|d| ring.dist2((unit.x_m, unit.z_m), (d.x_m, d.z_m)) <= d.r_m * d.r_m) {
                            return None;
                        }
                        u.kth_within(unit.x_m, unit.z_m, k, r, &mut scratch)
                    })
                    .collect()
            })
        })
        .collect();
    crate::par::run(threads, jobs).into_iter().flatten().collect()
}

/// The greedy pass of [`free_discs`], unit `i`'s disc radius from `radius(i, unit)`.
fn free_discs_by(u: &Units, held: &[Disc], ring: cubarium_voxel::WrapM, mut radius: impl FnMut(usize, &Unit) -> Option<f64>) -> Vec<Disc> {
    let mut discs: Vec<Disc> = held.to_vec();
    let mut free = Vec::new();
    for (i, unit) in u.list.iter().enumerate() {
        if discs.iter().any(|d| ring.dist2((unit.x_m, unit.z_m), (d.x_m, d.z_m)) <= d.r_m * d.r_m) {
            continue;
        }
        let Some(r) = radius(i, unit) else { continue };
        let d = Disc { owner: u64::MAX, male: None, x_m: unit.x_m, z_m: unit.z_m, r_m: r };
        if fits(&discs, &d, ring) {
            discs.push(d);
            free.push(d);
        }
    }
    free
}

/// **The claim maps from the bodies as they stand** (every tick, before the controllers read
/// them: a map is never stale and a loaded world reads the maps its run would have): each
/// nesting lineage's held patches in its own map (RS-SEAMS: [`ClaimMaps`]).
pub(crate) fn claim_maps<'a>(view: &VoxelView<'_>, config: &crate::FaunaConfig, animals: impl IntoIterator<Item = &'a Animal>, tick: u64) -> ClaimMaps {
    let mut discs: [Vec<Disc>; Founder::COUNT] = Default::default();
    for a in animals {
        if let Some(f) = a.founder
            && claims_ground(config, f)
            && let Some(p) = a.nesting.patch
        {
            discs[f.index()].push(Disc { owner: a.id, male: p.male, x_m: p.x_m, z_m: p.z_m, r_m: p.r_m });
        }
    }
    let mut maps = ClaimMaps::default();
    for f in Founder::ALL {
        if claims_ground(config, f) {
            maps.set(f, ClaimMap::of(view, std::mem::take(&mut discs[f.index()]), tick));
        }
    }
    maps
}

/// Whether `f` holds claims in a map: a lineage with a nesting table, and the skewgaze, whose
/// grounds are its pairs' (RS-SKEWGAZE).
fn claims_ground(config: &crate::FaunaConfig, f: Founder) -> bool {
    config.founder(f).nest.is_some() || f == Founder::Skewgaze
}

/// The claims the bodies of `lineage` hold now.
pub fn held_discs<'a>(animals: impl IntoIterator<Item = &'a Animal>, lineage: Founder) -> Vec<Disc> {
    animals
        .into_iter()
        .filter(|a| a.founder == Some(lineage))
        .filter_map(|a| a.nesting.patch.map(|p| Disc { owner: a.id, male: p.male, x_m: p.x_m, z_m: p.z_m, r_m: p.r_m }))
        .collect()
}

/// **A census of the nesting life** (the run summary): pairs, lone females, seated males,
/// floaters by sex, nests, eggs and nestlings, and the flowering units and the share of them under a claim.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct NestCensus {
    /// Held patches with both seats taken, held patches with no male, seated males.
    pub pairs: usize,
    pub lone_females: usize,
    pub males_seated: usize,
    /// Females with no patch, males with no seat.
    pub floaters_female: usize,
    pub floaters_male: usize,
    pub nests: usize,
    pub eggs: u64,
    pub nestlings: u64,
    pub units: usize,
    pub units_claimed: usize,
}

/// [`NestCensus`] of `lineage` in `animals` on the plants in `fv`.
pub fn census<'a>(view: &VoxelView<'_>, fv: &FloraView<'_>, animals: impl IntoIterator<Item = &'a Animal> + Clone, lineage: Founder, t: &Nesting) -> NestCensus {
    let mut c = NestCensus::default();
    for a in animals.clone() {
        if a.founder != Some(lineage) {
            continue;
        }
        match (female(a), a.nesting.patch, a.nesting.seat) {
            (true, Some(p), _) if p.male.is_some() => c.pairs += 1,
            (true, Some(_), _) => c.lone_females += 1,
            (true, None, _) => c.floaters_female += 1,
            (false, _, Some(_)) => c.males_seated += 1,
            (false, _, None) => c.floaters_male += 1,
        }
        if let Some(n) = a.nesting.nest {
            c.nests += 1;
            if n.hatched {
                c.nestlings += u64::from(n.count);
            } else {
                c.eggs += u64::from(n.count);
            }
        }
    }
    let u = units(view, fv, t.patch_radius_m);
    let ring = view.config.wrap_m();
    let discs = held_discs(animals, lineage);
    c.units = u.list.len();
    c.units_claimed = u.list.iter().filter(|x| discs.iter().any(|d| ring.dist2((x.x_m, x.z_m), (d.x_m, d.z_m)) <= d.r_m * d.r_m)).count();
    c
}

/// **The nesting life's steering** (BELLWING-LIFE-FIX), over a nesting flyer's own heuristic
/// and its light (a looming shadow still wins: it is left to the light's answer). In order:
///
/// 1. a body driven off a patch flies straight out of it while it shuns it ([`fly_out`]);
/// 2. a resident on a chase ([`NestState::chase`]) flies at the intruder (its row in the frozen
///    view, by id) until the chase ends or the intruder is gone;
/// 3. a mother with nestlings that are owed [`Nesting::visit_share`] of their growth (or the
///    rest of it), with that much reserve above her feeding floor, flies to the nest and holds
///    over it, at her own height, until the nesting step has fed them (feeding is by level
///    distance, [`Nesting::feed_m`]);
/// 4. with [`Nesting::stay_home`], a resident outside its patch (a holder's own disc, a male's
///    female's disc in the claim map) flies back toward its centre;
/// 5. a floater with a goal ([`NestState::seek`]) flies toward it until within half its radius.
///
/// `None`: its own steering goes on. `(actions, lift)`. Reads its own body, the claim map and
/// (for a chase) one other body by id; writes only its own chase when it ends.
pub(crate) fn steer_own(fauna: &mut crate::own::Own<'_>, view: &VoxelView<'_>) -> Option<(crate::controller::Actions, f64)> {
    use crate::own::Layer;
    let me = *fauna.me;
    let founder = me.founder?;
    let t = fauna.config.founder(founder).nest?;
    if me.attached.is_some() || me.state == crate::State::Asleep {
        return None;
    }
    if fauna.percept(me.id).is_some_and(|p| p.light.looming > 0.0) {
        return None;
    }
    let ring = view.config.wrap_m();
    let v = view.config.voxel_m;
    let tick = fauna.tick;
    let light = fauna.config.light;
    let pace = (light.lift_per_m, light.near_m, light.near_forward);
    // 1. Driven off: out of the patch.
    if let Some(centre) = shunned_here(fauna.base.get().claims.of(founder), &me, tick) {
        let lift = leg_lift(&me, view, fauna.config.founder(founder), &fauna.config.teachers)?;
        return Some((fly_out(&me, centre, ring), lift));
    }
    // 2. The chase: at the intruder.
    if let Some((target, until)) = me.nesting.chase {
        let at = if tick < until { fauna.layer().animals.index_of(target).map(|j| fauna.animal(j)) } else { None };
        match at {
            Some(o) => return Some(fly_to(&me, (o.pose.x, o.pose.y_m, o.pose.z), pace, ring, 0.0, 0.0)),
            None => fauna.me.nesting.chase = None,
        }
    }
    // 3. The nest: back to feed the young when they are owed a visit she can pay.
    if let Some(nest) = me.nesting.nest
        && nest.hatched
    {
        let sc = crate::body::effective_config(&fauna.config, &me);
        let (target, _) = brood_growth(&t, &nest, sc.body_max);
        let eggs = f64::from(nest.count.max(1)) * t.egg_fraction * sc.body_max;
        let load = (t.visit_share.max(0.0) * (target - eggs).max(0.0)).min((target - nest.organic).max(0.0));
        let spare = me.reserve - t.feed_floor * sc.reserve_of(me.body);
        if load > 0.0 && nest.owed >= load * (1.0 - 1e-9) && spare >= load {
            let p = crate::Pose::at_site(nest.site, v);
            return leg(&me, (p.x, p.z), pace, ring, 1.0, t.feed_m, view, fauna.config.founder(founder), &fauna.config.teachers);
        }
    }
    // 4. Home: back inside its patch.
    if t.stay_home {
        let disc = match (me.nesting.patch, me.nesting.seat) {
            (Some(p), _) => Some((p.x_m, p.z_m, p.r_m)),
            (None, Some(f)) => fauna.base.get().claims.of(founder).discs().iter().find(|d| d.owner == f).map(|d| (d.x_m, d.z_m, d.r_m)),
            _ => None,
        };
        if let Some((x, z, r)) = disc
            && ring.dist2((me.pose.x, me.pose.z), (x, z)) > r * r
        {
            return leg(&me, (x, z), pace, ring, 0.0, 0.0, view, fauna.config.founder(founder), &fauna.config.teachers);
        }
    }
    // 5. Seeking: a floater flies toward its goal (a free patch, or a patch with a free male
    // seat) until it is well inside it (half its radius); the nesting step claims or seats it.
    if me.nesting.patch.is_none()
        && me.nesting.seat.is_none()
        && let Some(s) = me.nesting.seek
        && ring.dist2((me.pose.x, me.pose.z), (s.x_m, s.z_m)) > 0.25 * s.r_m * s.r_m
    {
        return leg(&me, (s.x_m, s.z_m), pace, ring, 0.0, 0.0, view, fauna.config.founder(founder), &fauna.config.teachers);
    }
    None
}

/// **A leg to a place** (the flight home, to the nest, to a floater's goal): [`fly_to`]'s
/// heading and pace toward `to` (x, z), held inside `stop_m`, at the height [`leg_lift`] holds;
/// `None` where that gives way.
#[allow(clippy::too_many_arguments)]
fn leg(
    me: &Animal,
    to: (f64, f64),
    pace: (f64, f64, f64),
    ring: cubarium_voxel::WrapM,
    feed: f64,
    stop_m: f64,
    view: &VoxelView<'_>,
    phys: &crate::FounderPhysiology,
    teachers: &crate::TeacherConfig,
) -> Option<(crate::controller::Actions, f64)> {
    let lift = leg_lift(me, view, phys, teachers)?;
    let (go, _) = fly_to(me, (to.0, me.pose.y_m, to.1), pace, ring, feed, stop_m);
    Some((go, lift))
}

/// **The height on a nesting leg** (BELLWING-DECLINE): the lift a body flying out of a patch it
/// shuns, home, to its nest or to its goal holds on the way, as its own hover-sip teacher holds
/// its search height ([`crate::controller::HoverSip`], the same knobs): toward
/// `bellwing_cruise_altitude` of its band over the support face below, at
/// `bellwing_altitude_gain`, kept under cover closer overhead than `bellwing_roost_ceiling`;
/// blocked (its motor refused, `motor_refused`) by a drop ahead (the ground one voxel along its
/// heading is more than its band below it, where it would fit), it comes down toward the cruise
/// height over that ground; blocked by anything else with room to rise (under the band's top, open
/// overhead), it climbs. `None` when it is blocked with no room to rise: the leg gives way to its
/// own steering for that sample, which turns it from the wall.
///
/// (The legs held the body's own height, lift 0: a hill or a one-voxel lip on the line to the
/// goal stopped it there for good, a floater flying in place without feeding until it starved;
/// on the planned 512 world no seatless male reached a lone female's patch in six world days.)
pub(crate) fn leg_lift(me: &Animal, view: &VoxelView<'_>, phys: &crate::FounderPhysiology, teachers: &crate::TeacherConfig) -> Option<f64> {
    let Some(flight) = phys.flight else { return Some(0.0) };
    let band = flight.band_max_m;
    if !(band > 0.0) {
        return Some(0.0);
    }
    let v = view.config.voxel_m;
    let shape = crate::flight::Shape::of(phys, &flight, me.body);
    let altitude = ((me.pose.y_m - crate::surface_m(me.site.y, v)) / band).clamp(0.0, 1.0);
    let overhead = (crate::flight::overhead_clear(view, shape, me.pose.x, me.pose.z, me.pose.y_m, band) / band).clamp(0.0, 1.0);
    let fb = me.founder_state.feedback;
    let blocked = fb.attempted_equivalent > 0.0 && fb.delivered_equivalent / fb.attempted_equivalent < teachers.motor_refused;
    let open = overhead >= teachers.bellwing_roost_ceiling;
    let gain = teachers.bellwing_altitude_gain;
    if blocked {
        // A drop ahead, not a wall: flight refuses a move that leaves the body over its band
        // above the ground it would be over. One voxel along the heading, the body fits at this
        // height but the support face under it is more than the band below: come down toward
        // the cruise height over that lower ground, then the move goes through. (Climbing
        // there only widened the gap: a bird on a ridge slid along its edge for good.)
        let (fx, fz) = me.pose.forward();
        let (px, pz) = (me.pose.x + fx * v, me.pose.z + fz * v);
        if !crate::flight::blocked(view, shape, px, pz, me.pose.y_m)
            && let Some(s) = crate::flight::support_below(view, px, pz, me.pose.y_m)
        {
            let ahead = (me.pose.y_m - crate::surface_m(s.y, v)) / band;
            if ahead > 1.0 {
                return Some((gain * (teachers.bellwing_cruise_altitude - ahead)).clamp(-1.0, 1.0));
            }
        }
        return (open && altitude < 1.0 - LEG_BAND_TOP).then_some(1.0);
    }
    let lift = (gain * (teachers.bellwing_cruise_altitude - altitude)).clamp(-1.0, 1.0);
    Some(if open { lift } else { lift.min((gain * 0.5 * (overhead - altitude)).clamp(-1.0, 1.0)) })
}

/// A body within this of its band's top (a fraction of the band) is at it: a float tolerance, as
/// the hover-sip teacher's.
const LEG_BAND_TOP: f64 = 1e-3;

/// Toward `to` (x, y, z): full forward, `near_forward` inside `near_m`, held (no forward, no
/// turn) inside `stop_m`; the lift toward `to`'s height at `lift_per_m`. `pace` is
/// `(lift_per_m, near_m, near_forward)`, the light's approach.
pub(crate) fn fly_to(me: &Animal, to: (f64, f64, f64), pace: (f64, f64, f64), ring: cubarium_voxel::WrapM, feed: f64, stop_m: f64) -> (crate::controller::Actions, f64) {
    let (lift_per_m, near_m, near_forward) = pace;
    let (dx, dz) = ring.delta((me.pose.x, me.pose.z), (to.0, to.2));
    let dh = (dx * dx + dz * dz).sqrt();
    let lift = (lift_per_m * (to.1 - me.pose.y_m)).clamp(-1.0, 1.0);
    if dh <= stop_m {
        return (crate::controller::Actions { forward: 0.0, turn: 0.0, feed }, lift);
    }
    let forward = if dh <= near_m { near_forward } else { 1.0 };
    let want = if dh > 0.0 { dx.atan2(dz) } else { me.pose.heading_rad };
    (crate::hunt::head(me.pose.heading_rad, want, forward, feed), lift)
}

/// **Flying out of a shunned patch** (the controller's override for a driven-off body inside
/// the patch it shuns): straight away from the claim's centre at full forward, turning first
/// when it faces more than a right angle off, not feeding.
pub(crate) fn fly_out(me: &Animal, centre: (f64, f64), ring: cubarium_voxel::WrapM) -> crate::controller::Actions {
    let (dx, dz) = ring.delta(centre, (me.pose.x, me.pose.z));
    let want = if dx == 0.0 && dz == 0.0 { me.pose.heading_rad } else { dx.atan2(dz) };
    let tau = std::f64::consts::TAU;
    let diff = (want - me.pose.heading_rad + std::f64::consts::PI).rem_euclid(tau) - std::f64::consts::PI;
    crate::controller::Actions {
        forward: if diff.abs() > std::f64::consts::FRAC_PI_2 { 0.0 } else { 1.0 },
        turn: (diff / std::f64::consts::FRAC_PI_4).clamp(-1.0, 1.0),
        feed: 0.0,
    }
}

#[cfg(test)]
#[path = "nesting_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "birth_hitches_nesting_indep_tests.rs"]
mod birth_hitches_nesting_indep_tests;

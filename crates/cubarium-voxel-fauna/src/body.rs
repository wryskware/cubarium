//! **The phase-one founder body**: paid heading motion on the continuous pose, the
//! contact/taste receptors of the manifest, and the geometry a local bite is allowed to
//! touch (`design/voxel-senses-phase1-plan.md`, "Phase-one body and action contract").
//!
//! **The body is in metres** (`design/handoffs/voxel-body-anchors-2026-09-22.md`,
//! decisions §1, §2, §6). Its dimensions are its lineage's adult dimensions on the
//! [`FounderPhysiology`] times `(body / body_max)^(1/3)`, resolved into one [`Body`]
//! value that every consumer takes. It is an upright disc of radius `width / 2` on the
//! support layer, centred on the [`Pose`](crate::Pose)'s `(x, z)`, standing on the
//! support face one layer below its centre column, and it needs its own **height** of
//! void over that face. The forward mouth is the footprint plus the lineage's
//! `mouth_reach_length_fraction × length` beyond it, and it takes food from the physical
//! band between its mouth floor and ceiling fractions of height over the standing surface.
//! Contract v2 writes the same adult dimensions and anchor fractions into the
//! [`Manifest`](crate::Manifest)'s digest (D1); the geometry is still read from here.
//!
//! # What movement is allowed to do
//!
//! Forward effort sweeps the disc along the heading in bounded sub-steps of at most one
//! footprint radius, so a wall (a solid voxel at the body layer is at least one voxel
//! thick) cannot be tunnelled between endpoint checks. `x` wraps; on a strip the `z` ends
//! are hard walls felt by the contact receptors (D4), while on a torus `z` wraps too.
//!
//! **The body steps ledges.** A lineage has a step up and a step down in metres on its
//! [`FounderPhysiology`], converted to whole voxels once at the consumer by
//! [`FounderPhysiology::step_limits`], and a sub-step may put the centre column on a
//! support face at most `up` voxels above the body's own standing layer or `down` below
//! it (`design/handoffs/voxel-founder-step-2026-09-22.md`; the split is package
//! mobility's, `design/handoffs/voxel-mobility-2026-09-23.md`). A candidate is refused
//! when the centre column carries no such face — a wall, or a cliff edge: there is still
//! no falling — when the disc would overlap a solid in the layers the body needs, or when
//! the standing water there is deeper than the body can wade (a fraction of its current
//! height) **and** no shallower than the water it already stands in: a body caught in
//! deep water may always step toward the shallows.
//!
//! **A shredder climbs terrain walls** ([`FounderPhysiology::climbs_walls`]). Where its
//! sweep is refused by a riser taller than its step, or by an edge deeper than its step
//! down, it attaches to the face ([`wall_ascent`], [`wall_descent`]) and the step's
//! `founder_act` moves it along the face on later ticks; `step`'s module doc has the
//! rule. The standing layer, and
//! with it `site.y` and the pose's height, follow the destination. A refused step stops
//! the sweep: movement is constrained, the delivered motion is what actually happened,
//! and the requested equivalent displacement is paid for anyway. There is no graph
//! search, no waypoint, no nearest-food target and no turn-to-target anywhere in this
//! path — the controller's turn effort is the only yaw input there is.
//!
//! # Receptors
//!
//! Front/left/right contact receptors probe the footprint's boundary arc in their
//! direction (the arc centre and ±45°, at the footprint radius) for a solid voxel at the
//! layer a body *one climb higher* would occupy — the cell holding `0.5 × height` over
//! the standing surface, plus `climb`. **A solid the
//! body could step onto is not a wall**: a steppable ledge reads as open ground and a
//! cliff face or a taller wall reads exactly as it did before (the receptor is still one
//! layer, and the observation vector's shape is unchanged). A sample past the strip's
//! `z` edge reads solid at any height (D4): the edge of the world is a wall. The
//! underside receptor reads the support face under the centre.
//! `Wet` is the standing water at the foot, a valid zero when dry. `Taste` reads only
//! what the mouth region physically contacts: the browser tastes the foliage of a stand
//! whose crown cells reach the mouth region; the blind founder tastes actual litter stock
//! under its ground-level mouth, or valid-zero bare ground. Never a remote field query,
//! never a neighbour outside the reach.
//!
//! The sense modules (`Chem`, `Light`, `Cone`) are not this module's: it leaves them
//! **zero with validity 0** in the observation and fabricates nothing it does not measure.

use cubarium_voxel::weather::EcologyClocks;
use cubarium_voxel::{DT, VoxelView};
use cubarium_voxel_flora::{FloraView, Site};
use serde::{Deserialize, Serialize};

use crate::controller::Actions;
use crate::manifest::{Founder, Manifest};
use crate::{Animal, Reproduction, SpeciesConfig};
#[cfg(test)]
use crate::Fauna;

/// Below this much requested equivalent displacement an interval counts as "none
/// requested" for the motor-delivery channel, which then reads 1 by contract.
const NONE_REQUESTED: f64 = 1e-12;

// The anchor fractions, shared by both founders and listed as placeholders in
// `design/backlog.md` §1 (decisions §2 and §6; the brief
// `design/handoffs/voxel-body-anchors-2026-09-22.md`). They live on the physiology, not
// on the `Manifest`, because manifest geometry is part of the trained-policy digest.

/// The eye, as a fraction of body height over the standing surface.
const EYE_HEIGHT_FRACTION: f64 = 0.8;
/// The mouth band's ceiling, as a fraction of body height over the standing surface.
const MOUTH_CEILING_FRACTION: f64 = 1.33;
/// The contact receptors, as a fraction of body height over the standing surface.
const CONTACT_HEIGHT_FRACTION: f64 = 0.5;
/// The mouth's horizontal reach, as a fraction of body length ahead of the footprint.
const MOUTH_REACH_LENGTH_FRACTION: f64 = 0.25;

// The authored assimilation yields per food class (decisions §3; `design/backlog.md`
// §1). They are the two numbers the frozen table already ran on, named so that a food
// class can be re-yielded on its own: the shredder's litter yield and the browser's
// foliage yield. They are equal today, which is why this package moves no number.
/// [`FounderPhysiology::wall_climb_cost_factor`], both lineages: see the field.
const WALL_CLIMB_COST_FACTOR: f64 = 2.0;
/// [`FounderPhysiology::drown_after_s`], both lineages.
const DROWN_AFTER_S: f64 = 60.0;
/// Reference constants retained for `pub const` / `Pack::CHORISTER` static tables;
/// live defaults are derived from `EcologyClocks` in [`crate::derive`].
const SLEEP_UPKEEP: f64 = 1.0 / 3.0;
/// [`FounderPhysiology::wake_hunger`], every lineage: a sleeper wakes for hunger once its
/// reserve is under a tenth of its cap (1a, Wrysk 2026-10-02; 0.5 before).
const WAKE_HUNGER: f64 = 0.9;

/// [`FounderPhysiology::emergency_clear_hunger`], every lineage: the emergency latch
/// clears below this hunger (repair 2 item 7).
const EMERGENCY_CLEAR_HUNGER: f64 = 0.6;
/// [`Gut::s0`], every lineage: a fed body wants food at a nearly empty stomach.
const APPETITE_FLOOR: f64 = 0.15;
/// [`Gut::full_tolerance`], every lineage: the full event (repair 2 item 3).
const FULL_TOLERANCE: f64 = 0.98;
/// [`Gut::refill_gap`], every lineage (repair 3 item 3).
const REFILL_GAP: f64 = 0.1;
/// Reference ecological day (`EcologyClocks::DEFAULT.day_s`) for static const definitions.
const DAY_S: f64 = 720.0;
/// Reference biological year (`EcologyClocks::DEFAULT.bio_year_s`) for static const definitions.
const YEAR_S: f64 = 40.0 * DAY_S;
const K_METAB_OVER_DAY: f64 = 1.5;
const EFF_FRAC_ENDO: f64 = 0.67 + 0.33 * SLEEP_UPKEEP;
const DAILY_CHORISTER: f64 = 0.025 * K_METAB_OVER_DAY / EFF_FRAC_ENDO;

/// **The small invertebrates' young: their growth buffer** (YOUNG-GROWTH-2; Wrysk 2026-10-27,
/// "48h snails seems too long. id prefer they grow faster if possible", lifespans kept).
/// The capgnawer's and the ripple-snail's `growth_reserve_floor`, a quarter of the reserve
/// cap where the shared default holds half: an eighth of the young's own body (cap 0.5 x
/// body), 8-12 h of its upkeep, still four to six of its two-hour days without a bite. Each
/// unit of structure carries `1 + floor x reserve_cap` of income (the buffer grows with the
/// cap), so this alone cuts the young's time to breeding size by about a tenth and lets a
/// hatchling's endowment (0.4 of its cap) grow from the first tick instead of first filling
/// to half. Plausible, untuned.
pub const SMALL_YOUNG_GROWTH_RESERVE_FLOOR: f64 = 0.25;
/// **The small invertebrates' young: their gut's mass exponent** (YOUNG-GROWTH-2): intake at
/// a full stomach goes as `body^0.5` for the capgnawer and the ripple-snail, where the shared
/// default is Kleiber's 0.75, so a hatchling at 0.12 of the adult digests and bites 2.9x the
/// adult's per unit of itself (1.7x at 0.75) and eats a third of what an adult eats. The adult
/// at `body_max` is unchanged. Small grazers and detritivores grow up in a quarter to a half
/// of their lives because a juvenile's intake per unit of body runs far above an adult's;
/// 0.5 is the bottom of this knob's plausible band (`design/parameters.md`). With the floor
/// above, the mean-field time from hatchling (0.12) to breeding size (0.4) at nine tenths of
/// the gut ceiling falls from about 13 h to 7.4 h for the capgnawer and from 20 h to 11.4 h
/// for the snail, against their 24 h median life
/// (`runs/young-growth-2-2026-10-27/prediction.md`). Plausible, untuned.
pub const SMALL_YOUNG_GUT_MASS_EXPONENT: f64 = 0.5;

/// Reference litter yield for the fallback food tables.
const LITTER_YIELD: f64 = 0.5;

/// LJ-GROW (Wrysk 2026-10-10): the lanternjaw's assimilation yield, every food class. A
/// predatory insect assimilates about 0.8-0.9 of the prey it eats (Slansky & Scriber 1985,
/// carnivorous insects' approximate digestibility), and here the reserve then pays upkeep
/// and builds structure at par, so the yield stands for assimilation less construction
/// overhead (~0.7 of it): about 0.6. The shipped presets carried 0.469 (searched).
pub const LANTERNJAW_YIELD: f64 = 0.6;

/// LJ-GROW (d), Wrysk 2026-10-10 ("im not opposed to adjusting the breeding rate"): the
/// lanternjaw's brood share, the fraction of a grown body's net income saved for its next
/// clutch (the shared rule's 0.5 elsewhere).
pub const LANTERNJAW_BROOD_SHARE: f64 = 0.75;
/// **Protein digestibility per food class** (N-POOL, Wrysk 2026-10-14: "flesh about 0.9,
/// insects about 0.8, plants lower"), in [`crate::Food::ALL`] order: the share of a bite's
/// protein N absorbed, whatever the share of its matter
/// ([`FounderPhysiology::protein_digestibility`]). Apparent digestibility, endogenous faecal N
/// lumped in, since nothing else here charges it.
/// - **Litter 0.5**: leaf litter's protein is mostly tannin- and lignin-bound, with microbial
///   protein on it; litter-feeding macroarthropods assimilate litter poorly (commonly 10-30 %
///   of its mass, David 2014, Soil Biol Biochem 76:109), its N better than its mass. A
///   placeholder between that and fresh foliage.
/// - **Cap tissue 0.7**: mushroom protein is about 0.7-0.9 digestible, the chitin walls binding
///   some (Crisan & Sands 1978, in *The Biology and Cultivation of Edible Mushrooms*).
/// - **Carrion 0.9**: meat's true protein digestibility is about 0.94-0.97 (FAO 2013, *Dietary
///   protein quality evaluation in human nutrition*) and carnivores' apparent figure about 0.9;
///   carrion is part decayed, so the low end.
/// - **Foliage 0.65**: Robbins et al. 1987 (Ecology 68:98) give apparent digestible protein =
///   0.93 · CP − 3.67 (% of dry matter) for tannin-free forage, about 0.65 at foliage's
///   n_tissue 0.02 (CP 12.5 %); tannins lower it further.
/// - **Film 0.75**: algal protein behind cell walls is about 0.7-0.85 digestible (Becker 2007,
///   Biotechnol Adv 25:207).
/// - **Nectar 0.8**: its little N is mostly free amino acids, absorbed almost whole, and the
///   pollen lumped in with it is 0.5-0.9 digestible to pollen eaters (Roulston & Cane 2000,
///   Plant Syst Evol 222:187).
/// - **Fruit 0.5**: pulp is protein-poor (CP ~6 %), where Robbins' equation gives about 0.35;
///   the vaulttree's nut (CP ~16 %) about 0.7, and both are this class.
/// - **Larva 0.8**: insect protein is about 0.76-0.98 digestible, chitin binding some
///   (Rumpold & Schlüter 2013, Mol Nutr Food Res 57:802).
pub const PROTEIN_DIGESTIBILITY: [f64; crate::Food::COUNT] = [0.75, 0.75, 0.90, 0.70, 0.75, 0.85, 0.80, 0.90];

fn default_protein_digestibility() -> [f64; crate::Food::COUNT] {
    PROTEIN_DIGESTIBILITY
}

/// What a grazer builds out of a unit of foliage (ECO-C3, Stage B P4).
const FOLIAGE_YIELD: f64 = 0.45;
/// Reference yield for film and for cap tissue outside the capgnawer's diet.
const CAP_FILM_YIELD: f64 = 0.50;
/// Nectar sugar absorption (ECO-C3, Stage B P4).
const NECTAR_YIELD: f64 = 0.90;

/// The yield of **fruit** (ECO-C3, Stage B P4: 0.65, kept under 2/3 so cubarium-search's
/// ×1.5 yield gene stays a fraction).
const FRUIT_YIELD: f64 = 0.65;
/// **Larvae's assimilation yield** for a larva eater (ECO-C3, Stage B P4).
const LARVA_YIELD: f64 = 0.75;
/// Carrion yield of the meat eaters other than the Veilhound (ECO-C3, Stage B P4).
const MEAT_YIELD: f64 = 0.75;

/// The seedporter's body volume over the frondgrazer's (F3): 0.5 × 0.25 × 0.2 m over
/// 0.75 × 0.375 × 0.375 m, r ≈ 0.237. A derivation, not a knob, as
/// [`LOFTSTRIDER_VOLUME_RATIO`] is.
pub const SEEDPORTER_VOLUME_RATIO: f64 = (0.5 * 0.25 * 0.2) / (0.75 * 0.375 * 0.375);
/// The chorister's body volume over the lanternjaw's (roster R3): 1.4 × 0.35 × 0.6 m over
/// 1.0 × 0.25 × 0.45 m, r ≈ 2.61 (the 0.8 m tail is geometry only). A derivation, not a
/// knob.
pub const CHORISTER_VOLUME_RATIO: f64 = (1.4 * 0.35 * 0.6) / (1.0 * 0.25 * 0.45);
/// The bellwing's mass against the littershredder's (F1): `body_max` 0.001 (x1, the
/// note's number) over the shredder's 0.0125.
pub const BELLWING_MASS_RATIO: f64 = 0.001 / 0.0125;

/// The capgnawer's shipped [`crate::Reproduction::egg_fungus_radius_m`], metres: eggs within
/// half a metre of a glowcap with caps (about its own two body lengths). Plausible, untuned.
const CAPGNAWER_EGG_FUNGUS_RADIUS_M: f64 = 0.5;

/// The capgnawer's body volume over the littershredder's (roster R1): 0.25 × 0.21 ×
/// 0.19 m over 0.375 × 0.125 × 0.125 m. A derivation, not a knob: the physiology fields
/// it scales are the knobs.
pub const CAPGNAWER_VOLUME_RATIO: f64 = (0.25 * 0.21 * 0.19) / (0.375 * 0.125 * 0.125);

/// The ripple-snail's body volume over the littershredder's (roster R2b): 0.19 × 0.19 ×
/// 0.063 m over 0.375 × 0.125 × 0.125 m. A derivation, not a knob, as
/// [`CAPGNAWER_VOLUME_RATIO`] is.
pub const RIPPLE_SNAIL_VOLUME_RATIO: f64 = (0.19 * 0.19 * 0.063) / (0.375 * 0.125 * 0.125);

/// The loftstrider's **hull** volume over the frondgrazer's body (roster R1): 1.5 × 0.55
/// × 0.45 m over 0.75 × 0.375 × 0.375 m. Its 2.2 × 2.2 × 3.4 m envelope is legs and
/// fronds, so it is not used here.
/// **COLONIST-BODY: the colonist's mass against the frondgrazer's**, the lineage of its size
/// class: the roadmap's ~13 kg settler (`design/colony-sim-roadmap-2026-10-19.md` §8 Q2, "At
/// ~13 kg, 100 colonists eat roughly what 30 people would") over the ~20 kg the harvest budget
/// takes for a frondgrazer (`design/7_Research/harvest-budget-2026-10-19.md` §2: drawn 4
/// voxels, a 10–30 kg animal). By mass, not by body box: an upright 0.25 × 0.25 × 1 m box is
/// mostly limbs and air. With the frondgrazer's own mass factor
/// ([`crate::gut_mass_factor`]) the colonist then holds the grazer's org-units per kilogram,
/// as every body of that size should (Wrysk's food-budget decision: animals eat a real share).
/// The knobs are the scaled `fauna.founders.colonist.core.*` stocks this builds.
pub const COLONIST_MASS_RATIO: f64 = 13.0 / 20.0;
/// **The rimling's mass over the bellwing's** (RS-SEAMS; design note 2026-12-03: about 1 g
/// live, 0.3 g dry, against the bellwing's 3 g dry): 0.1, so its shipped adult is 0.3 g dry.
pub const RIMLING_MASS_RATIO: f64 = 0.0003 / 0.003;
/// **The skewgaze's mass over the bellwing's** (RS-SEAMS; design note 2026-12-03: "blue jay
/// ... around 80g" live, 24 g dry, against the bellwing's 3 g dry): 8, so its shipped adult
/// is 24 g dry. Its box is the bellwing's at twice the length (8 = 2³).
pub const SKEWGAZE_MASS_RATIO: f64 = 0.024 / 0.003;

/// **The skewgaze's flight ceiling** over the support face below, metres (RS-SKEWGAZE-FIX):
/// the full-grown vaulttree's height (`flora.species.vaulttree.crown_height_m` top, 6.5 m), so
/// a pair reaches every point of the crown its nest is in. Shipped as
/// `fauna.founders.skewgaze.flight.band_max_m`.
pub const SKEWGAZE_BAND_MAX_M: f64 = 6.5;

pub const LOFTSTRIDER_VOLUME_RATIO: f64 = (1.5 * 0.55 * 0.45) / (0.75 * 0.375 * 0.375);

/// **A living body's physical geometry**, in metres, resolved from its lineage's
/// [`FounderPhysiology`] and its current structure.
///
/// One value, handed to every consumer, so the animal is the same animal at the tick, in
/// the presenter, in the seeder and in a diagnostic, and the grid appears only where a
/// length is turned into cells (`design/voxel-encounter-contract-2026-09-21.md` §4).
/// Every field is an absolute length: the dimensions are the adult's times
/// `(body / body_max)^(1/3)` (decisions §1) and the anchors are the physiology's
/// fractions of those.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    /// Nose to tail.
    pub length_m: f64,
    /// Across; the footprint is a disc of half this.
    pub width_m: f64,
    /// Standing surface to the top of the back. The void a body needs is this tall.
    pub height_m: f64,
    /// The eye, metres over the standing surface.
    pub eye_m: f64,
    /// The mouth band is `[mouth_floor_m, mouth_ceiling_m]` over the standing surface.
    pub mouth_floor_m: f64,
    pub mouth_ceiling_m: f64,
    /// The contact receptors, metres over the standing surface.
    pub contact_m: f64,
    /// How far ahead of the footprint the mouth reaches, in metres.
    pub mouth_reach_m: f64,
}

impl Body {
    /// The footprint disc's radius: half the body's width.
    pub fn footprint_radius(&self) -> f64 {
        self.width_m / 2.0
    }

    /// The void this body needs over the face it stands on, in whole voxels:
    /// `ceil(height / voxel)`, never below one. The clearance is the **body**, not the
    /// mouth: `mouth_reach_up_voxels` is no longer read for geometry.
    pub fn headroom_voxels(&self, voxel_m: f64) -> u32 {
        if !(voxel_m > 0.0) || !self.height_m.is_finite() || self.height_m <= 0.0 {
            return 1;
        }
        let cells = (self.height_m / voxel_m).ceil();
        if !cells.is_finite() || cells < 1.0 {
            return 1;
        }
        (cells as u32).max(1)
    }

    /// The crown layers the mouth band reaches from `standing_y`: the cells whose slab
    /// overlaps `[surface + mouth_floor_m, surface + mouth_ceiling_m]` by a positive
    /// amount. A touch at exactly the floor or the ceiling contributes nothing.
    pub fn mouth_layers(&self, standing_y: u32, voxel_m: f64) -> std::ops::RangeInclusive<i64> {
        crate::encounter::band_layers(standing_y, voxel_m, self.mouth_floor_m, self.mouth_ceiling_m)
    }

    /// The layer the contact receptors probe: the cell holding `contact_m` over the
    /// standing surface. For either founder on either shipped grid this is the body's
    /// own layer, which is where the receptors always were — it is now *derived* from
    /// the body rather than assumed.
    pub fn contact_layer(&self, standing_y: u32, voxel_m: f64) -> u32 {
        if !(voxel_m > 0.0) || !self.contact_m.is_finite() || self.contact_m < 0.0 {
            return standing_y + 1;
        }
        let up = (self.contact_m / voxel_m).floor();
        if !up.is_finite() || up < 0.0 {
            return standing_y + 1;
        }
        standing_y + 1 + up.min(f64::from(u32::MAX / 2)) as u32
    }
}

/// A founder's own physiology: the digestive and upkeep numbers in the ordinary
/// [`SpeciesConfig`] shape, plus the two phase-one cost settings the manifest's schema
/// deliberately does not carry (cost coefficients change how good a policy can be, not
/// what a slot means, so they stay out of the digest).
///
/// The physiology table is **frozen** for the first ES pilots
/// (`design/voxel-senses-phase1-plan.md`): genetic variation and cost optimisation are
/// later experiments.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FounderPhysiology {
    /// The numbers the ordinary animal rules run on when the body carries this
    /// founder's marker: upkeep, bite rate, assimilation, thresholds and densities.
    pub core: SpeciesConfig,
    /// Fruit's bite half-stock, raw org-units at the mouth. `None` uses
    /// `core.bite_half_stock`; other foods always retain that stock scale.
    #[serde(default)]
    pub fruit_bite_half_stock: Option<f64>,
    /// This lineage's giving-up threshold, fraction of the gut's full fill rate.
    /// `None` uses `teachers.give_up_fraction`; `Some(0)` disables giving up.
    #[serde(default)]
    pub give_up_fraction: Option<f64>,
    /// CARE-COSTS: this lineage's healing cost, organic per unit of wound per unit of body.
    /// `None` uses [`crate::PredationConfig::heal_cost`]. Real injury raises a body's own
    /// resting metabolism by a share, so a lineage whose upkeep per body sits far from the
    /// shared cost's (the Veilhound's) carries its own.
    #[serde(default)]
    pub heal_cost: Option<f64>,
    /// **LS-ROAM, the patch against elsewhere** (`crate::forage`): a heuristic body
    /// still-feeding also gives the patch up when its bites' trailing offer falls under this
    /// times its own remembered intake while foraging (`teachers.give_up_memory_s`), a
    /// factor; 1 is the marginal value theorem's rule (leave when the patch falls to the
    /// habitat's average), 0 off (the gut-only threshold, as before).
    #[serde(default)]
    pub give_up_vs_memory: f64,
    /// **LS-BROWSE, slow picking** (Wrysk 2026-10-14, "yes on loftstriders"): the share of
    /// the gut's full-effort bite (`gut.bite_per_body_s`) its mouth picks of a stand's foliage
    /// per second, a fraction. Leaves are picked, not gulped: below 1 the body takes longer to
    /// fill and spends more of its waking time eating, while what it can hold and digest (the
    /// gut's `k`, `τ`, yield) and so its daily offtake stay as they were. Foliage only; 1 is
    /// the gut's own bite (every lineage but the loftstrider).
    #[serde(default = "one")]
    pub foliage_handling: f64,
    /// **LS-BROWSE, easy leaves first**: a foliage bite at a stand is scaled by
    /// `share^strip_exponent`, where `share` is the edible foliage of the layers its mouth
    /// reaches over what those layers hold above their grazing floors when the stand is full
    /// (its own full, `alpha × wood`; not a mass-scaled `bite_half_stock`). The leaves easiest
    /// to pick go first, so a tree's bites shrink as it is stripped, its offer falls and the
    /// leave rule moves the body on to the next tree. 0 off (every lineage but the
    /// loftstrider): the bite does not see how stripped the stand is.
    #[serde(default)]
    pub strip_exponent: f64,
    /// The named configurable motor respiration coefficient: organic matter respired
    /// per unit of body per second at **full cruise** (equivalent displacement equal to
    /// `cruise`). Below full cruise the cost scales with the requested equivalent
    /// displacement `|v| + r·|yaw rate|`, so an attempt a wall blocks still pays, and
    /// turning while stopped pays. The frozen default sets full cruise at the same rate
    /// as basal upkeep.
    pub motor_respiration_per_s: f64,
    /// The lineage's **cruise**, in body lengths per second (decisions: pace is calibrated
    /// in body lengths, 1 BL/s; the lanternjaw's 0.6 wins by the lunge and not the
    /// chase, slower than a fleeing grazer). The motion rule's full forward is this ×
    /// the adult length ([`FaunaConfig::manifest`](crate::FaunaConfig::manifest)); the
    /// manifest's digest carries the frozen table's value.
    pub cruise_body_lengths_per_s: f64,
    /// The yaw cap, radians per second: full turn effort turns this fast.
    pub yaw_cap_rad_per_s: f64,
    /// The lineage's **step up and step down in metres**: how far up, and how far down, a
    /// body may put its feet in one sub-step, and therefore what counts as a ledge rather
    /// than a wall or a cliff (`design/handoffs/voxel-founder-step-2026-09-22.md`). The
    /// contract records both (D1). Converted to whole
    /// voxels once at the consumer by [`FounderPhysiology::step_limits`], which rounds
    /// **down**: a riser is a step when its height is within the limit.
    ///
    /// Browser **0.375 m both ways**, its own height (Fable, 2026-09-23). The brief had
    /// 0.75 m down (its own length), but a drop it cannot climb back is a pit, and the
    /// heuristic browsers walked into them and starved (seed 4's browser #15, two
    /// voxels down a hollow at 32 min). A longer drop comes back after the retrain, when
    /// a policy can learn to avoid pits. Shredder **0.25 m both ways**: a long crawler steps what its
    /// front segments reach, two thirds of its 0.375 m length, and taller risers are walls
    /// it climbs. That is the step it effectively had on the 0.25 m presets, where the old
    /// 0.125 m rounded up to a whole voxel. Measured: at a literal 0.125 m every 0.25 m
    /// terrace of the default preset became a wall, and the shredders spent 51 % of their
    /// time on faces (≈ 500 climbs an hour, seeds 1–2) against 8–10 % at 0.25 m.
    pub step_up_m: f64,
    pub step_down_m: f64,
    /// Whether this lineage **climbs vertical terrain**: a
    /// riser taller than its step up is a face it can go up, an edge deeper than its step
    /// down a face it can go down, at half its walking pace. Stands are never faces. The
    /// shredder does ("basically centipedes"); the browser does not.
    pub climbs_walls: bool,
    /// The motor cost of a second on a wall, **× the walking cost at the same effort**.
    ///
    /// **2.0.** Climbing at half pace the legs still cycle as they would walking, and the
    /// body is lifted besides: at the shredder's 0.375 m/s cruise, lifting at 0.19 m/s
    /// costs `g · w / η` ≈ 9.8 × 0.19 / 0.25 ≈ 7.4 W/kg, against ≈ 7–10 W/kg for level
    /// walking at a small arthropod's cost of transport (≈ 20–28 J/kg/m) — so about as
    /// much again. The browser never climbs a wall and never pays it.
    pub wall_climb_cost_factor: f64,
    /// The pace of a wall climb, **× the cruise** (half walking pace, a decision of package
    /// mobility): climbing a riser or a drop of `rise_m` takes `rise_m / (fraction ×
    /// cruise)`. The shredder climbs; the browser never does and never reads it.
    pub climb_speed_fraction: f64,
    /// The deepest standing water the body walks into, **× its current height**: browser
    /// 0.5 (0.19 m for the adult), shredder 0.25 (≈ 3 cm), the brief's numbers. A juvenile
    /// is shorter, so it wades shallower water.
    pub wade_height_fraction: f64,
    /// Standing water deeper than this **× its current height** over its feet is water it
    /// is under: 1.0, its own height.
    pub drown_height_fraction: f64,
    /// Seconds it must be under, **continuously**, before it drowns: 60, the brief's
    /// number. A tick out of the water resets the count.
    pub drown_after_s: f64,
    /// The **adult** body, in metres: length, width and height
    /// (`design/handoffs/voxel-body-anchors-2026-09-22.md`; decisions §1). The ladder's
    /// animal at the sizes — browser 0.75 × 0.375 × 0.375 m, shredder 0.375 ×
    /// 0.125 × 0.125 m. Contract v2 (D1) reads the [`Manifest`](crate::Manifest)'s
    /// `body_length_m` / `body_width_m` / `body_height_m` and its 1 BL/s cruise off these,
    /// so moving them moves the trained-policy digest. A living body's dimensions are
    /// these times `(body / body_max)^(1/3)` ([`FounderPhysiology::body_at`]).
    /// Placeholders, `design/backlog.md` §1.
    pub adult_length_m: f64,
    pub adult_width_m: f64,
    pub adult_height_m: f64,
    /// The eye, as a fraction of body height over the standing surface (decisions §6:
    /// 0.8). A placeholder, `design/backlog.md` §1.
    pub eye_height_fraction: f64,
    /// The mouth band's ceiling, as a fraction of body height over the standing surface
    /// (decisions §2: 1.33, the dossier's raised neck). A placeholder.
    pub mouth_ceiling_fraction: f64,
    /// The mouth band's **floor**, as a fraction of body height over the standing
    /// surface: the band is `[floor, ceiling] × height`. 0 for every lineage so far (a
    /// mouth that reaches the ground); a tall browser that feeds well above it sets more.
    /// Ground pools (litter, carrion) are taken at the standing face whatever the floor.
    pub mouth_floor_fraction: f64,
    /// **The sloppy feeder's spill** (roster R1): this fraction of every bite's withdrawn
    /// tissue goes to the litter pool at its standing face instead of its mouth, a
    /// mass-balance flow (the ledgers close). 0 for every lineage but the loftstrider
    /// (0.25). The plant layer gives the whole bite (its `consumed_*`); the animal books
    /// it eaten and at once deposits this share of it, organic, mineral and energy pro
    /// rata, as litter at its standing face (`deposited_*`), before assimilating the rest.
    pub bite_spill_fraction: f64,
    /// The contact receptors' height, as a fraction of body height over the standing
    /// surface (0.5). A placeholder.
    pub contact_height_fraction: f64,
    /// The mouth's horizontal reach ahead of the footprint, as a fraction of body
    /// length (decisions §2: 0.25, "as today"). A placeholder.
    pub mouth_reach_length_fraction: f64,
    /// **Assimilation yield per [`crate::Food`] class**, in [`crate::Food::ALL`] order
    /// (decisions §3; placeholders, `design/backlog.md` §1).
    ///
    /// The assimilation rule is `min(yield · organic, mineral / n_tissue)`, and this is
    /// the `yield` it reads, chosen by what was eaten rather than by who ate it, because a
    /// detritivore with three foods has no single one.
    ///
    /// Every lineage fills all four honestly, including classes its diet never reaches:
    /// a zero there would be a trap for whoever adds a food later.
    pub yield_by_food: [f64; crate::Food::COUNT],
    /// **Protein digestibility per [`crate::Food`] class** (N-POOL), in [`crate::Food::ALL`]
    /// order: the share of a bite's mineral (its protein N) the gut absorbs into the
    /// absorbed-N pool ([`crate::Animal::n_pool`]); the rest leaves in the dung. Separate
    /// from [`FounderPhysiology::yield_by_food`], the share of the matter absorbed. By what
    /// was eaten, not who ate it ([`PROTEIN_DIGESTIBILITY`] for every lineage).
    #[serde(default = "default_protein_digestibility")]
    pub protein_digestibility: [f64; crate::Food::COUNT],
    /// `f`, the declared share of the body's **total** structure that is sensor/organ
    /// tissue: 5% for the blind founder, 10% for the browser. The body's structure
    /// stock is the total; the sensor share is counted within it once — no second
    /// ledger — and the body's usual maintenance applies to the total. Adding organs
    /// raised paid structure when the founder was sized from a core budget; it came
    /// with no free reserve or energy.
    pub organ_structure_fraction: f64,
    /// When this lineage is awake. RHYTHMS-CADENCE (Wrysk 2026-10-09): every lineage but the
    /// lanternjaw (dark-active) and the ripple-snail (its own night-and-rain rule) leans
    /// ([`crate::Activity::Leaning`], its [`FounderPhysiology::rhythm`]).
    pub active: crate::Activity,
    /// **Its activity window** (LURE, [`crate::ActiveWindow`]): hours after sunset and before
    /// sunrise it is awake on top of [`FounderPhysiology::active`]. Zero for every lineage
    /// but the bellwing (1 h each side: dusk and dawn flights).
    #[serde(default)]
    pub active_window: crate::ActiveWindow,
    /// Switch: hunt and light the flower mimic in daylight as well as darkness.
    #[serde(default)]
    pub lure_daylight: bool,
    /// Metres from a flower at which a daytime mimic holds its ambush.
    #[serde(default)]
    pub flower_ambush_m: f64,
    /// Switch: a fruit eater also catches profitable small prey within reach
    /// (bellwings, littershredders and small lanternjaw juveniles for the seedporter).
    #[serde(default)]
    pub catch_bellwings: bool,
    /// Switch: its own rules take carrion off the ground. Stored meat handed to its
    /// gut by the colony is separate. Missing fields keep ground feeding enabled.
    #[serde(default = "default_scavenge_carrion")]
    pub scavenge_carrion: bool,
    /// **Switch: its body carries pollen** (SEEDPORTER-POLLEN, Wrysk 2026-10-09:
    /// "seedporters should also polinate by moving accross them or around them"): open
    /// latticevine flowers its body touches as it moves pick pollen up and are visited by
    /// pollen from another flower ([`crate::flight::brushed_flowers`]). On for the
    /// seedporter; a sip visit (the bellwing's) is its own rule and needs no switch.
    #[serde(default)]
    pub pollen_by_contact: bool,
    /// **Switch: it weighs its foods by what they build** (ROLES5, role call 5A, the
    /// capgnawer): at a mouth holding several of its foods it takes the one whose **bite is
    /// worth** most, and its taste reads that worth ([`FounderPhysiology::mouth_weigh`]): the
    /// bite's share of a full bite (`offer / (stock + K)`, the gut's own diminishing bite)
    /// times the food's [`FounderPhysiology::yield_by_food`] over the best yield in its
    /// diet ([`FounderPhysiology::food_worth`]). A bite saturates in stock, so a deep pile of
    /// a weak food (the capgnawer's litter) is worth no more than a shallow one and always
    /// tastes weak, under a cap holding a few crumbs (CAPGNAWER-CAPS: weighing the stock
    /// itself let the wide world's litter piles, several units deep, outrank and outtaste
    /// cropped caps). Its forager stays to feed only on food worth
    /// `teachers.capgnawer_stay_worth`, eating weaker food on the move while its search goes
    /// on. Off: every food is worth its stock, the richest-stock rule.
    #[serde(default)]
    pub taste_by_yield: bool,
    /// Switch: its [`FounderPhysiology::hunter`] table is the **opportunistic catch's**
    /// (the seedporter's, MIMIC), so it exists only while [`FounderPhysiology::catch_bellwings`]
    /// is on, and carrion is food only then. A dedicated predator (lanternjaw, Veilhound)
    /// leaves this off: its table has no switch. Behaviour reads the table through
    /// [`FounderPhysiology::active_hunter`] and the mouth's diet through
    /// [`FounderPhysiology::eating_diet`].
    #[serde(default)]
    pub opportunist: bool,
    /// Metres above the hunter's base: maximum prey base height for a catch.
    #[serde(default)]
    pub catch_ceiling_m: f64,
    /// Organic units: minimum carrion yield less the expected strikes' upkeep cost.
    #[serde(default)]
    pub catch_gain_min: f64,
    /// Metres: radius in which sensed low bellwing clusters invite a foray (0 disables).
    #[serde(default)]
    pub catch_foray_m: f64,
    /// Bodies: minimum nearby, sensed, profitable low bellwings to leave fruit search.
    #[serde(default)]
    pub catch_foray_min: f64,
    /// Seconds: maximum fruit-search detour without a catch, then avoid its fruitless patch.
    #[serde(default)]
    pub catch_foray_s: f64,
    /// What upkeep costs while it sleeps, **× its basal upkeep**: 0.5 for endotherm-like
    /// lineages, 0.3 for the ectotherm-like shredder, ripple-snail, capgnawer and
    /// lanternjaw (`design/ecology-timescales-2026-10-02.md` 1a; provisional). A flyer
    /// perched while grounded by rain ([`crate::Mobility::rain_grounded`]) pays it too.
    pub sleep_upkeep: f64,
    /// Hunger overrides sleep: a body whose hunger (the reserve's shortfall from its cap,
    /// 0 full to 1 empty) is at or above this stays awake and forages. 0.9 (1a, 2026-10-02;
    /// 0.5 before): a sleeper wakes with a tenth of its reserve, on the emergency latch
    /// ([`Animal::emergency`](crate::Animal::emergency)).
    pub wake_hunger: f64,
    /// **The emergency latch's clear line** (repair 2 item 7): a body whose emergency
    /// latch went on at `wake_hunger` keeps it until its hunger is below this. 0.6.
    pub emergency_clear_hunger: f64,
    /// **The minimal gut** ([`Gut`]): the stomach, its digestion, the bite and the
    /// appetite.
    pub gut: Gut,
    /// `Some` for a **carnivore** (`design/predation-and-flight-2026-09-28.md` §2.1,
    /// §2.3, §2.12): its prey list and size window, the strike and the lure. `None` for
    /// every lineage that eats no animal. Its satiated rest went with the minimal gut: a
    /// fed hunter is one whose eating latch is off.
    pub hunter: Option<Hunter>,
    /// The damage multiplier a hit is reduced by, `1 − armour` (§2.7): the grazer's saddle
    /// shield 0.25, the shredder 0.
    pub armour: f64,
    /// The species factor of the dodge (§2.3's table): frondgrazer 0.5, littershredder
    /// 0.3. The lanternjaw is in nobody's prey list yet, so its 0 is never read.
    pub agility: f64,
    /// The counter-strike (§2.7, [`Counter`]): a grown body a strike reaches wounds its
    /// attacker. `None` but for the lanternjaw (HUNT-ESCAPE).
    pub counter: Option<Counter>,
    /// **Formidable when grown** (LANTERNJAW-LIFE, Wrysk 2026-10-10: "super vulnerable up
    /// to a size, then its formidable"): a body at or past its `birth_body` counts as this ×
    /// its structure in every hunter's size window ([`Hunter::prey_max_ratio`],
    /// [`crate::is_prey_of`]), dimensionless, at least 1. 1 (every lineage but the
    /// lanternjaw): its own size.
    #[serde(default = "one")]
    pub adult_size_window_factor: f64,
    /// **The org-unit mass scale this physiology was built at**: `scale_mass`
    /// multiplies the seven absolute quantities of `core` and records the factor here.
    /// The `Self` senses reference a fraction of an adult at this mass
    /// (`manifest::SELF_REFERENCE_RULE`); food references remain in food units.
    /// The founding gate judges a body as a x1 one with it.
    #[serde(default = "one")]
    pub mass_scale: f64,
    /// Taste's default food reference, organic units per site: `offer / reference`
    /// enters the cue saturation curve `c / (c + 1)`. Independent of eater mass and
    /// scent emission. The default preserves the old reference at shipped mass:
    /// `emit_reference` 0.05 times the common `mass_scale` 30 ([`crate::COMMON_MASS_SCALE`]),
    /// giving 1.5 food units.
    #[serde(default = "default_taste_reference_food")]
    pub taste_reference_food: f64,
    /// Optional food-reference override, organic units per site. Seedporter and
    /// bellwing use their own small-food reference. With no override, a film-only
    /// diet uses the world's film capacity per site; other diets use
    /// `taste_reference_food`. Neither reference follows `scale_mass`.
    #[serde(default)]
    pub taste_reference: Option<f64>,
    /// **What it eats** ([`crate::Diet`]): the food classes its mouth takes, each from its
    /// own source. Shredder `[litter, carrion]` (it lost the caps in roster R1), browser
    /// `[foliage]`, lanternjaw `[carrion]`, capgnawer `[cap_tissue, litter]`, loftstrider
    /// `[foliage]`. Not a number, so it has no registry row; set it in TOML as
    /// a list of food names.
    pub diet: crate::Diet,
    /// **How a fresh world founds it** ([`Founding`]): bodies, or the egg bank's clutches.
    pub founding: Founding,
    /// Where a founding body is placed ([`FoundingSite`]); unread for [`Founding::Clutches`].
    pub founding_site: FoundingSite,
    /// AtFood founding puts this lineage's bodies in one component of its walk graph.
    /// Real world: a giraffe herd or family shares a range.
    #[serde(default)]
    pub founding_together: bool,
    /// Minimum walkable faces in an AtFood founding region; 0 admits any size.
    /// Real world: a home range must be big enough to live in.
    #[serde(default)]
    pub founding_min_region_faces: u32,
    /// **How many** a fresh world founds: bodies, or for [`Founding::Clutches`] clutches.
    /// The code default of a new lineage is 0, so training worlds are unchanged until a
    /// preset turns it on (`[fauna.founders.<lineage>] founding_count = N`). Shredder 8,
    /// browser 8, lanternjaw 3 clutches.
    pub founding_count: usize,
    /// **Founded per world, not per land area**: the founding never scales
    /// [`FounderPhysiology::founding_count`] by the world's dry support area. `true` for
    /// the megafauna that live as one group per world (Wrysk, 2026-10-09: "one veilhound
    /// pack and one loftstrider family per wide d96 world … all those numbers scale
    /// proportionally to wide except for vh/ls"). Not a number, so it has no registry row.
    #[serde(default)]
    pub founding_per_world: bool,
    /// **The smallest viable group** arrival by capacity brings in
    /// ([`crate::ArrivalConfig`]), in `founding_count`'s units (bodies, clutches or packs).
    /// 0 is the founding count the world would have placed at founding (scaled by land
    /// unless founded per world). A positive group is a count as written, never scaled by
    /// land: the smallest group that can live, whatever the world's size. Defaults
    /// ([`arrival_group_of`]): the frondgrazer 6, the bellwing 9, the lanternjaw 2
    /// clutches, the other small lineages founded by density 4; the Veilhound 1 group (of
    /// its [`Pack::arrival_size`], a mated pair); 0 (the founding count) for the
    /// loftstrider, founded per world. The fewest that arrive: with
    /// `fauna.founding.arrival.fill` on, up to the founding count arrive when the supply
    /// carries them.
    #[serde(default)]
    pub arrival_group: usize,
    /// **The movement a body is costed at before any body exists** (arrival by capacity's
    /// spend, `cubarium_voxel_sim::arrival::budget`): the share of cruise motor effort an
    /// awake body is assumed to spend moving, the pyramid tool's `effort`. Per lineage
    /// because the lineages move very differently: 0.3 (eco_lint's) for all but the
    /// Veilhound, whose measured spend it reproduces ([`arrival_effort_of`]).
    #[serde(default = "default_arrival_effort")]
    pub arrival_effort: f64,
    /// **A water-bound body** (roster R2b, the ripple-snail): it never drowns, pays no
    /// wade refusal, and refuses a step whose destination support face has no standing
    /// water within [`FounderPhysiology::water_margin_m`]. `false` for every other
    /// lineage. Not a number, so it has no registry row.
    pub aquatic: bool,
    /// An aquatic body's reach out of the water, metres: a step's destination face must
    /// have standing water within this distance (0.25 for the ripple-snail). Unread for a
    /// lineage that is not [`FounderPhysiology::aquatic`].
    pub water_margin_m: f64,
    /// `Some` for an **amphibious** body (AMPHIBIOUS-SNAIL, Wrysk 2026-10-06, the
    /// ripple-snail): an [`FounderPhysiology::aquatic`] body that also crawls out onto wet
    /// ground on a drying clock ([`Amphibious`]). `None` keeps the water-bound rule
    /// (`water_margin_m` only), as for every other lineage.
    #[serde(default)]
    pub amphibious: Option<Amphibious>,
    /// **Where an egg-layer's clutch goes** ([`EggSite`]): a face holding litter (the
    /// shredder, the capgnawer) or a face holding film (the ripple-snail). Not a number,
    /// so it has no registry row.
    pub egg_site: EggSite,
    /// `Some` for a **flyer** (F1, predation-and-flight §3.2–3.4, §3.8): its span, band,
    /// flight costs and weather response; the lineage has the `Fly` and `Perched` modes.
    /// `None` for every walker.
    #[serde(default)]
    pub flight: Option<Flight>,
    /// `Some` for a **glider** (F3, predation-and-flight §3.5, the seedporter): it climbs
    /// the stems of tall stands and latticevine-covered faces, perches in crowns and glides
    /// down from height; the lineage has the `Climb`, `Glide` and `Perched` modes. Its
    /// climb pace and cost are [`FounderPhysiology::climb_speed_fraction`] and
    /// [`FounderPhysiology::wall_climb_cost_factor`]. `None` for every other lineage.
    #[serde(default)]
    pub glider: Option<Glider>,
    /// `Some` for a lineage that **carries seeds in its gut** (F3, the seedporter): a fruit
    /// meal records the source species' seeds, voided at the body's face after the
    /// transit time. `None` for every other lineage.
    #[serde(default)]
    pub gut_seeds: Option<GutSeeds>,
    /// `Some` for a lineage whose young are **larvae on a host's leaves** (LARVA,
    /// `design/larva-nuts-plan-2026-10-12.md` §3): its clutches go into the larva field
    /// ([`crate::larva::LarvaField`]) on a latticevine or a crowned vaulttree, and its
    /// adults emerge from there. `None` for every lineage today (BELLWING-LIFE retired the bellwing's larvae, 2026-12-07).
    #[serde(default)]
    pub larva: Option<crate::larva::Larva>,
    /// `Some` for a lineage that **nests on a held flower patch** (BELLWING-LIFE,
    /// [`crate::nesting`]): its females claim patches, nest and raise one or two young at a
    /// time; its animal rule does not breed. `None` for every other lineage (the bellwing's
    /// only).
    #[serde(default)]
    pub nest: Option<crate::nesting::Nesting>,
    /// Larvae's bite half-stock, raw org-units of visible larvae at the mouth (LARVA §4,
    /// the seedporter's `larva_bite_half_stock`). `None` uses `core.bite_half_stock`.
    #[serde(default)]
    pub larva_bite_half_stock: Option<f64>,
    /// **Larva sight** (LARVA §4): larvae on a host are seen within this distance, metres,
    /// by close visual search (caterpillars are cryptic). 0: it never looks for larvae.
    #[serde(default)]
    pub larva_sight_m: f64,
    /// **Coat factor for burrs** (springturf spread, 2026-10-04): how readily a seed that
    /// latches on a passing body holds to this lineage's coat, multiplying the plant's
    /// per-contact pickup chance (`flora.*.burr_pickup`). 0 picks up nothing; 1 is a
    /// coat as catchy as the plant's chance assumes. Proposed from each body
    /// (`placeholder`'s `burr_coat_of`), for Wrysk to judge.
    #[serde(default)]
    pub burr_coat: f64,
    /// **Its senses** ([`SenseTable`]; SENSES-CORE): sight, hearing, tremor and smell, each
    /// with its range and floor. Read by [`crate::perception`] for a lineage whose table is
    /// `live` (the Veilhound in S1); inert for the others until S2 and S3.
    #[serde(default)]
    pub senses: SenseTable,
    /// **Its ground response** (S2, [`crate::Vigilance`]): what its heuristics do with what its
    /// live table senses. Inert while its table is not live.
    #[serde(default)]
    pub vigilance: crate::Vigilance,
    /// **Its sprint** (GAIT, [`crate::Sprint`]): the gait above cruise its rush or ground
    /// flight asks for, and the stamina that limits it. None for a lineage that only walks.
    #[serde(default)]
    pub sprint: crate::Sprint,
    /// **Its hunker** (HUNKER, [`crate::Hunker`]): the armoured defence a herd lineage takes
    /// instead of flight. Off for every lineage but the frondgrazer.
    #[serde(default)]
    pub hunker: crate::Hunker,
    /// **Its group pull** (HERD-PULL, [`crate::Herding`]): its heuristic keeps it near the kin
    /// it knows (a herd, a troop, a calf's family). Off for the lineages that do not herd.
    #[serde(default)]
    pub herding: crate::Herding,
    /// **Its bowel** (LATRINE, [`crate::Bowel`]): whether it holds its waste for the colony to
    /// send somewhere, and the numbers of its urge. Off (voids where it stands every
    /// `gut_void_s`) for every lineage but the colonist.
    #[serde(default)]
    pub bowel: crate::Bowel,
    /// **Its nursing** (SP-NURSE, [`crate::Nursing`]): a live-bearing mother passes reserve to
    /// her dependent young near her, and they follow her. Off for every lineage but the
    /// seedporter.
    #[serde(default)]
    pub nursing: crate::Nursing,
    /// Picking attached larvae off another body of the same lineage; missing table is off.
    #[serde(default)]
    pub grooming: crate::Grooming,
    /// **Its intent arbitration and slots** (CONTRACTS, [`crate::IntentKnobs`]): the hold,
    /// margin and temperature its top layer and its rules' records share, the subject's
    /// expiry and §11.1's bounded slots.
    #[serde(default)]
    pub intent: crate::IntentKnobs,
    /// **Its two-layer brain's holding knobs** (TWO-LAYER, [`crate::BrainArbitration`]): the
    /// top layer's rate, its hold, margin and temperature, and the time-in-intent scale.
    /// Read only by a menu lineage's two-layer brain; a heuristic or a plain brain ignores it.
    #[serde(default)]
    pub brain: crate::BrainArbitration,
    /// **Its kick** (CONTRACTS, [`crate::kick::Kick`]): the loftstrider's (LS-DEFEND,
    /// [`crate::kick::kick_of`]); `None`, no kick, for every other lineage.
    #[serde(default)]
    pub kick: Option<crate::kick::Kick>,
    /// **Its family defence** (LS-DEFEND, [`crate::Defence`]): the threat-time intent layer.
    /// On for the loftstrider, off for the rest.
    #[serde(default)]
    pub defence: crate::Defence,
    /// **Its young's pace and roaming** (YOUNG-ROAM, [`crate::roam::Young`]): a young body's
    /// pace by its own length, the loosening leash and excursions.
    #[serde(default)]
    pub young: crate::roam::Young,
    /// **Its calls and its hearing of them** (CONTRACTS, [`crate::calls::CallTable`]): no
    /// range for a lineage without call kinds.
    #[serde(default)]
    pub calls: crate::calls::CallTable,
    /// **Its rest physiology** (CALLS-REST, [`crate::sleep::RestTable`]): off (the whole rest
    /// deep) but for the loftstrider and the Veilhound.
    #[serde(default)]
    pub rest: crate::sleep::RestTable,
    /// Young leaving an oversized pack or herd, with all matter returned
    /// to face litter. Defaults off, so old configs and saved worlds retain their rule.
    #[serde(default)]
    pub dispersal: crate::Dispersal,
    /// **Its jump down when trapped** (DROP, [`crate::DropRule`]): off its route graph with no
    /// walking way back on and no glide, it jumps down past its step, at a wound. No jump for
    /// the bellwing and the ripple-snail.
    #[serde(default)]
    pub drop: crate::DropRule,
    /// **Its wade-out** (WADE-OUT, [`crate::WadeRule`]): held in water past its depth, it
    /// swims the least-deep way out within its drown clock. Off for the lanternjaw.
    #[serde(default)]
    pub wade: crate::WadeRule,
    /// **Its daily leaning** (RHYTHMS-CADENCE, [`crate::Rhythm`]): read while
    /// [`FounderPhysiology::active`] is [`crate::Activity::Leaning`].
    #[serde(default)]
    pub rhythm: crate::Rhythm,
    /// **Its stop-and-go pace** (RHYTHMS-CADENCE, [`crate::Cadence`]) while it searches or
    /// forages on its own heuristic. Off for the lineages that are not paced.
    #[serde(default)]
    pub cadence: crate::Cadence,
    /// `Some` for a **pack lineage** (roster R3, the chorister; predation-and-flight
    /// §2.10, §2.14): its pack, den, breeding, provisioning, territory, chase and call
    /// numbers ([`Pack`]). `None` for every other lineage.
    #[serde(default)]
    pub pack: Option<Pack>,
    /// `Some` for a lineage whose bodies keep **bonds, a pedigree and scent marks** (BONDS
    /// stage 1, [`crate::Social`]): the Veilhound. `None` for every other lineage.
    #[serde(default)]
    pub social: Option<crate::Social>,
    /// **Its temperament table** (TEMPERAMENT, [`crate::temperament`]): the dial strengths and
    /// the inheritance knobs. Every lineage ships the same calls.
    #[serde(default)]
    pub temperament: crate::TemperamentTable,
    /// **Its nectar pigment uptake** (BELLWING-PIGMENT, [`crate::pigment::PigmentUptake`]): the
    /// bellwing's gain and fade; off (no pigment) for every other lineage.
    #[serde(default)]
    pub pigment: crate::pigment::PigmentUptake,
    /// **THIRST-B: its adult water need**, m³ per world day ([`crate::wild_thirst`]): the water an
    /// adult loses in a world day and must take back from food or by drinking; a growing body
    /// needs it × `body / body_max`. Derived from the metabolic clock as upkeep is
    /// ([`crate::wild_thirst::need_derived`]). 0: its food covers its water, and it carries no
    /// thirst (every lineage but the frondgrazer, the loftstrider and the Veilhound).
    #[serde(default)]
    pub water_need_m3_per_day: f64,
    /// Days of this body's water need it can drink per second at a bank.
    /// At 0.1, half a day's shortfall takes five seconds.
    #[serde(default = "default_drink_days_per_s")]
    pub drink_days_per_s: f64,

}

fn default_drink_days_per_s() -> f64 { 0.1 }

/// A pack lineage's table ([`FounderPhysiology::pack`], roster R3; the chorister's numbers
/// are Brief R3's decisions, the rest placeholders).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pack {
    /// **The pack seam**: the size window measures prey against the summed body of the
    /// striker's packmates (itself included) within this, metres. 6.
    pub pack_radius_m: f64,
    /// Adults per pack at founding ([`Founding::Pack`]); the first is the breeder. 4.
    pub pack_size: usize,
    /// **VH-PAIR** (Wrysk 2026-12-07, asked whether a pair, one pack of four or two packs
    /// arrive: "a pair is fine"): adults in a group that **arrives by capacity**
    /// ([`crate::ArrivalConfig`]), bodies: the first two an unrelated mated pair, the rest
    /// their grown young, as at founding. Readiness tests this many bodies' need. 0: `pack_size`.
    /// 2: a dispersing pair, as wolves settle new ground (later packs come from their young
    /// leaving and pairing). Founding at start still places `pack_size`.
    #[serde(default = "pack_arrival_size")]
    pub arrival_size: usize,
    /// A den is covered: solid within this over its face, metres. 3.
    pub den_cover_m: f64,
    /// Nursery and provisioning radius around the den, metres. Adults
    /// resting or sleeping use the smaller `rest_radius_m`.
    pub den_radius_m: f64,
    /// Metres from the den a hungry dependent pup may visit a carcass with a grown
    /// packmate feeding there. Defaults to the founding territory radius (10 m).
    #[serde(default = "pack_pup_feast_m")]
    pub pup_feast_m: f64,
    /// **BONDS-EAT** (Wrysk 2026-12-05: "pups can come out of the den to eat at the kill"): a
    /// dependent pup at least this share of `independence_age_s` old travels: hungry, it goes
    /// out to a kill within `pup_kill_m` of its den ([`crate::pack::tactics`]). A younger one
    /// keeps to `pup_feast_m` and is fed at the den. 0.5: wolves lead pups to kills from about
    /// three months, half their six of dependence (a placeholder).
    #[serde(default = "pack_pup_travel_age_fraction")]
    pub pup_travel_age_fraction: f64,
    /// **BONDS-EAT**: metres from the den a pup old enough to travel goes to a kill — one a
    /// grown packmate it sees feeds at, or where a regroup howl of its pack came from. 30 (a
    /// placeholder: past the 20-25 m a pack's kills lie from its den in the scenes).
    #[serde(default = "pack_pup_kill_m")]
    pub pup_kill_m: f64,
    /// **BONDS-PUPFLEE** (Wrysk 2026-12-05: "pups run home when strangers show up"): a
    /// dependent pup that senses a grown Veilhound not of its pack (by odour) runs to its
    /// den and stays within `den_radius_m` while it senses one and for this long after it last
    /// did, seconds ([`crate::pack::tactics`]). 60 (a placeholder: a stranger gone from sight for
    /// a minute no longer keeps the litter in).
    #[serde(default = "pack_pup_flee_hold_s")]
    pub pup_flee_hold_s: f64,
    /// **BONDS-PUPFOLLOW** (Wrysk 2026-12-05: pups follow a carer out to a kill, "i mean i had
    /// imagined 2 tbh"): a hungry pup old enough to travel, at its den, trails a grown packmate it
    /// sees walk out from the den hungry, keeping this far behind it, metres, and no farther
    /// from the den than `pup_kill_m` ([`crate::pack::tactics`]). 0: pups trail no one (a
    /// packmate seen feeding and the pack's howl still bring them). 3 (a placeholder: about two
    /// grown body lengths, near enough to keep it in sight).
    #[serde(default = "pack_pup_follow_m")]
    pub pup_follow_m: f64,
    /// **BONDS-PUPFOLLOW**: a trailing pup that has not sensed its carer for this long, seconds,
    /// gives it up and walks home; until then it walks to where it last sensed it. 10 (a
    /// placeholder: a carer gone for a few of its own strides is lost).
    #[serde(default = "pack_pup_follow_lost_s")]
    pub pup_follow_lost_s: f64,
    /// Young in one litter: 2 up to this. 4.
    pub litter_size_max: u32,
    /// The breeder's litters are at least this far apart, seconds. 3 clock-days (the
    /// default day clock's 7,200 s day).
    pub litter_interval_s: f64,
    /// A pup cannot strike until this age, seconds; then it joins the
    /// pack. 1 clock-day.
    pub independence_age_s: f64,
    /// **BONDS-FOUNDERS** (Wrysk 2026-12-05: founders arrive as "young adults like a
    /// dispersing pair"): a grown founder of the lineage (the world's stock and any later
    /// arrival) that does not arrive old (`founder_old_share`, VH-AGES) is at least this many
    /// times `independence_age_s` old when it arrives, drawn
    /// uniformly up to `founder_age_max` ([`crate::draw_banded_lifespan_ticks`]). 1.0: no
    /// founder is younger than the age a pup joins its pack.
    #[serde(default = "pack_founder_age_min")]
    pub founder_age_min: f64,
    /// **BONDS-FOUNDERS**: ...and at most this many times `independence_age_s`. 1.5: a narrow
    /// band just past independence, the young of the season before; with the shipped clocks
    /// 20 to 30 world days of a lifespan whose median is 120 (a placeholder).
    #[serde(default = "pack_founder_age_max")]
    pub founder_age_max: f64,
    /// **VH-AGES** (Wrysk 2026-12-08: "about a third of founders arrive old"): the chance, 0 to
    /// 1, that a grown founder arrives old, its age drawn in `[founder_old_age_min,
    /// founder_old_age_max] × independence_age_s` in place of the young band
    /// ([`Pack::founder_age_band_s_of`]). One in three: about a third of the founders.
    #[serde(default = "pack_founder_old_share")]
    pub founder_old_share: f64,
    /// **VH-AGES**: an old founder is at least this many times `independence_age_s` old when it
    /// arrives. 3.0: with the shipped clocks 60 world days of a lifespan whose median is 120,
    /// maned, with 40 to 60 days left (old in meetings once past `tactics.old_age`).
    #[serde(default = "pack_founder_old_age_min")]
    pub founder_old_age_min: f64,
    /// **VH-AGES**: ...and at most this many times `independence_age_s`. 4.0: 80 world days.
    #[serde(default = "pack_founder_old_age_max")]
    pub founder_old_age_max: f64,
    /// An adult at the den passes reserve to the hungriest pup there while its reserve is
    /// above this fraction of its reserve cap. 0.6.
    pub provision_reserve_fraction: f64,
    /// The provisioning transfer, organic units per second per unit of the giver's body; it
    /// caps both paths, the regurgitated meal and the reserve fallback. CARE-COSTS (Wrysk
    /// 2026-11-02, option 2): about 1–2× the giver's best reserve gain, as real mothers fund
    /// lactation from extra intake (2–4× non-breeding, Hammond & Diamond 1997) rather than by
    /// draining. The Veilhound's 8.8e-5 (0.32 body/h; web-solve-c, Wrysk 2026-11-03, was
    /// 1.6e-4) sits in that band; the regurgitated meal shares the rate.
    pub provision_rate_per_s: f64,
    /// The share of a transfer the pup receives; the rest is respired. 0.7.
    pub provision_efficiency: f64,
    /// A chase is dropped after this long without progress, seconds (CHURN: closing on its
    /// target, or working it — a wound or pry gained). 20.
    pub chase_give_up_s: f64,
    /// **CHURN, the commitment**: in a stalled chase, another
    /// target takes the hunt only when it is worth at least this many times the current
    /// target (CHURN2: prospect × body, both weighed with the pack's participants and no
    /// awareness; hysteresis: an equal or slightly better prey never steals it).
    #[serde(default = "pack_switch_margin")]
    pub switch_margin: f64,
    /// **STRIKE, the last metres**: within this of its target (centre to centre), with the
    /// target in its jaw band from where it stands and a straight walk to it, a member leaves
    /// its route and its flank point and steers to its **stand-off**, facing the prey: it turns
    /// in place to a prey to its side or behind it, steps off from one inside its outline, and
    /// never presses into it ([`crate::pack`]'s close-in). Metres; 0 turns it off.
    #[serde(default = "pack_close_in_m")]
    pub close_in_m: f64,
    /// ...the stand-off: the jaw's reach ahead of its centre (`jaw_forward_length_fraction`)
    /// plus this share of the strike's reach (`strike_reach_length_fraction`), from the prey's
    /// centre; 0 stands it at the jaw (where a lunge that cannot move still meets it), 0.5 in
    /// the middle of the strike capsule.
    #[serde(default = "pack_stand_off_reach_fraction")]
    pub stand_off_reach_fraction: f64,
    /// **PIT, the way out**: a member standing off its route graph (no node within its
    /// footprint of where it stands: a stream channel, a slope ledge, a pocket its disc fits
    /// but the graph's margin does not) walks back onto it by the shortest way its own body can
    /// step — its own disc, step and wade depth, face by face — searched this far round it,
    /// metres, rather than pressing on straight at its goal into a riser. 0: off.
    #[serde(default = "pack_pit_search_m")]
    pub pit_search_m: f64,
    /// **PIT-2, the turn onto a route's next leg**: a member walking its route (home, to a
    /// strike face, behind the draw's leader, or onto the graph) steers at the farthest node
    /// its line reaches on the graph within a controller period's walk, slows to land on it
    /// within the period, and while turning walks no faster than carries it this many voxels
    /// across its line in a period. (At its full pace it ran two or three columns past the
    /// next node at a bend, off the graph onto a ledge it could not leave.) 0: no limit on
    /// the turn.
    #[serde(default = "pack_route_swing_voxels")]
    pub route_swing_voxels: f64,
    /// **PIT-2, the litter at the den**: the breeder carrying a litter goes home and stays
    /// within half the den radius until it gives birth (not in an emergency), so its pups are
    /// born where they live; BONDS-STAY: from `tactics.hold_term_share` of its gestation before
    /// term, and while it nurses young under the travel age ([`crate::pack::holds_den`]). False:
    /// it gives birth wherever it is, and no carrier or mother holds the den.
    #[serde(default = "pack_whelp_at_den")]
    pub whelp_at_den: bool,
    /// How often a litter away from its den is read for a den nearer it (VH-LITTER),
    /// seconds. The lineage's walking route components a pack takes prey in are kept
    /// current (ROUTE-GRAPH, [`crate::Fauna::routes`]), not rebuilt on this clock. 60.
    #[serde(default = "pack_route_refresh_s")]
    pub route_refresh_s: f64,
    /// **DEN-FLOOD**: a den counts as flooded (left for a dry site, and not walked home to)
    /// when its standing water is deeper than this fraction of an adult's wade depth
    /// ([`FounderPhysiology::wade_depth_m`]), dimensionless. Damp ground or a film of float
    /// dust is not a flood: a den held 1.7e-18 m and the pack treated it as one. 0.1 (the
    /// Veilhound wades 0.3 m, so 3 cm: a puddle a body lies in notices, a trace does not).
    #[serde(default = "pack_den_flood_wade_fraction")]
    pub den_flood_wade_fraction: f64,
    /// A pack takes prey only within this share of what it covers in a chase on foot:
    /// route distance at most `cruise × chase_give_up_s × route_reach_fraction`. 0.8.
    #[serde(default = "pack_route_reach_fraction")]
    pub route_reach_fraction: f64,
    /// Search radius around the founding point or current range, metres. Dry, reachable
    /// roofed sites beat open ground; glowcap darkness then sky visibility break ties.
    pub den_search_m: f64,
    /// An idle adult that is not the breeder walks back to within this of the breeder,
    /// metres: the pack keeps together between hunts. A placeholder.
    pub follow_radius_m: f64,
    /// Metres from the den centre within which an adult rests or sleeps, on the den
    /// level; capped by `den_radius_m` so a small nursery stays small.
    #[serde(default = "pack_rest_radius_m")]
    pub rest_radius_m: f64,
    /// Fraction of reserve above the emergency-wake floor available for the trip home.
    /// The route estimate includes awake basal upkeep and motor cost; 0 permits no trip.
    #[serde(default = "pack_home_reserve_share")]
    pub home_reserve_share: f64,
    /// **The stalk** (S2, [`crate::vigil::stalk`]): closing on its prey beyond `commit_m`, a
    /// member walks no faster than keeps its emission under this fraction of the prey's
    /// hearing floor; 0 does not stalk. 0.7.
    #[serde(default = "pack_stalk_margin")]
    pub stalk_margin: f64,
    /// ...and rushes within this of it, metres. 2.5.
    #[serde(default = "pack_commit_m")]
    pub commit_m: f64,
    /// ...and stands still while a prey it sees is in a scan pause (a switch, no registry
    /// row).
    #[serde(default = "pack_stalk_freeze")]
    pub stalk_freeze: bool,
    /// **The breeding reserve** (LIFE-HISTORY): the breeder conceives only with its reserve at
    /// or above this fraction of its reserve cap. 0: no threshold beyond the ordinary surplus.
    #[serde(default)]
    pub breed_reserve_fraction: f64,
    /// **A litter by condition** (LIFE-HISTORY; a switch, no registry row): the litter is
    /// `1 + floor(c × litter_size_max)`, at most `litter_size_max`, where `c` is the breeder's
    /// reserve fraction above `breed_reserve_fraction` as a share of the rest of the cap
    /// (`(r − f) / (1 − f)`), so a breeder in poor condition has one pup and a full one the
    /// most. Off: the old uniform draw on 2..=`litter_size_max`. Either way never more young
    /// than its reserve above the surplus floor funds.
    #[serde(default)]
    pub litter_by_condition: bool,
    /// **The giver feeds itself first** (PUP): an adult at the den regurgitates its meal to a
    /// pup only while its own reserve is at or above this fraction of its cap; below it, it
    /// keeps the meal (wolves and lions in poor condition eat at the kill and carry home only
    /// a surplus: Mech & Boitani 2003; Packer et al. 1988). 0: the old rule, the giver's
    /// condition never matters.
    #[serde(default)]
    pub regurgitate_reserve_fraction: f64,
    /// **Scramble provisioning** (PUP; a switch, no registry row): food at the den goes to the
    /// strongest begging pup first (the largest body, then the fullest reserve, then the lowest
    /// id) instead of the hungriest, so a short ration feeds the strong and the runt starves
    /// (brood reduction: wolf and lion young compete for what is brought). Off: the old
    /// hungriest-first rule, which shares a short ration out evenly.
    #[serde(default)]
    pub provision_scramble: bool,
    /// **A pup lives on its reserve** (PUP; a switch, no registry row): a pup whose reserve is
    /// spent and whose stomach is empty has starved. A growing young body has little fat and
    /// no structure to spare: it starves within days of its last meal, where an adult lives
    /// for weeks off its own tissue (wolf pups in a lean summer, Mech 1977; Fuller, Mech &
    /// Cochrane 2003; lion cubs, Packer et al. 1988). Off: a pup starves as an adult does,
    /// only when its structure falls under `body_min` — and a newborn's birth stores, built
    /// into structure, outlast its whole dependence (PUP's diagnosis: an unfed newborn lives
    /// 63,000 s, independence is 21,600 s).
    #[serde(default)]
    pub pup_starves_on_empty: bool,
    /// A target dropped alive (broken off, late or lost) is not taken again for this, seconds.
    #[serde(default = "pack_shun_s")]
    pub shun_s: f64,
    /// **VH-TACTICS** ([`crate::Tactics`]): the Veilhound hunts by its own senses — tests,
    /// cuts off, intercepts, encircles, harries and gives up. On for the Veilhound; off runs
    /// the old pack tactic above (the comparison arm).
    #[serde(default)]
    pub tactics: crate::Tactics,
}

fn pack_shun_s() -> f64 {
    Pack::CHORISTER.shun_s
}
fn pack_switch_margin() -> f64 {
    Pack::CHORISTER.switch_margin
}
fn pack_close_in_m() -> f64 {
    Pack::CHORISTER.close_in_m
}
fn pack_stand_off_reach_fraction() -> f64 {
    Pack::CHORISTER.stand_off_reach_fraction
}
fn pack_pit_search_m() -> f64 {
    Pack::CHORISTER.pit_search_m
}
fn pack_route_swing_voxels() -> f64 {
    Pack::CHORISTER.route_swing_voxels
}
fn pack_rest_radius_m() -> f64 {
    Pack::CHORISTER.rest_radius_m
}

fn pack_home_reserve_share() -> f64 {
    Pack::CHORISTER.home_reserve_share
}

fn pack_whelp_at_den() -> bool {
    Pack::CHORISTER.whelp_at_den
}

fn pack_stalk_margin() -> f64 {
    Pack::CHORISTER.stalk_margin
}

fn pack_commit_m() -> f64 {
    Pack::CHORISTER.commit_m
}

fn pack_stalk_freeze() -> bool {
    Pack::CHORISTER.stalk_freeze
}

fn pack_route_refresh_s() -> f64 {
    Pack::CHORISTER.route_refresh_s
}

fn pack_den_flood_wade_fraction() -> f64 {
    Pack::CHORISTER.den_flood_wade_fraction
}

fn pack_route_reach_fraction() -> f64 {
    Pack::CHORISTER.route_reach_fraction
}

fn pack_pup_feast_m() -> f64 {
    Pack::CHORISTER.pup_feast_m
}

fn pack_arrival_size() -> usize {
    Pack::CHORISTER.arrival_size
}

fn pack_pup_travel_age_fraction() -> f64 {
    Pack::CHORISTER.pup_travel_age_fraction
}

fn pack_pup_kill_m() -> f64 {
    Pack::CHORISTER.pup_kill_m
}

fn pack_founder_age_min() -> f64 {
    Pack::CHORISTER.founder_age_min
}

fn pack_founder_age_max() -> f64 {
    Pack::CHORISTER.founder_age_max
}

fn pack_founder_old_share() -> f64 {
    Pack::CHORISTER.founder_old_share
}

fn pack_founder_old_age_min() -> f64 {
    Pack::CHORISTER.founder_old_age_min
}

fn pack_founder_old_age_max() -> f64 {
    Pack::CHORISTER.founder_old_age_max
}

fn pack_pup_flee_hold_s() -> f64 {
    Pack::CHORISTER.pup_flee_hold_s
}

fn pack_pup_follow_m() -> f64 {
    Pack::CHORISTER.pup_follow_m
}

fn pack_pup_follow_lost_s() -> f64 {
    Pack::CHORISTER.pup_follow_lost_s
}

impl Pack {
    /// **Adults in a group arriving by capacity** ([`Pack::arrival_size`]; 0 reads as
    /// `pack_size`).
    pub fn arrival_bodies(&self) -> usize {
        if self.arrival_size > 0 { self.arrival_size } else { self.pack_size }
    }

    /// **A grown founder's age band** at arrival, seconds (BONDS-FOUNDERS):
    /// `[founder_age_min, founder_age_max] × independence_age_s`.
    pub fn founder_age_band_s(&self) -> (f64, f64) {
        (self.founder_age_min * self.independence_age_s, self.founder_age_max * self.independence_age_s)
    }

    /// **A grown founder's age band** at arrival, seconds (VH-AGES): the old band
    /// `[founder_old_age_min, founder_old_age_max] × independence_age_s` when `old`, else the
    /// young one ([`Pack::founder_age_band_s`]). Which one a founder draws is
    /// [`crate::draw_founder_life`]'s, at `founder_old_share`.
    pub fn founder_age_band_s_of(&self, old: bool) -> (f64, f64) {
        if old {
            (self.founder_old_age_min * self.independence_age_s, self.founder_old_age_max * self.independence_age_s)
        } else {
            self.founder_age_band_s()
        }
    }

    /// **A litter by condition** (LIFE-HISTORY, [`Pack::litter_by_condition`]): a breeder at
    /// reserve fraction `r` has `1 + floor(c × litter_size_max)` young, at most
    /// `litter_size_max`, with `c = (r − f) / (1 − f)` clamped to `[0, 1]` and `f` the
    /// [`Pack::breed_reserve_fraction`].
    pub fn condition_litter(&self, r: f64) -> u32 {
        let hi = self.litter_size_max.max(1);
        let f = self.breed_reserve_fraction.clamp(0.0, 1.0);
        let c = if f < 1.0 { ((r - f) / (1.0 - f)).clamp(0.0, 1.0) } else { 1.0 };
        (1 + (c * f64::from(hi)).floor() as u32).min(hi)
    }

    /// Derive the Veilhound's pack table from `clocks` and its awake maintenance rate.
    pub fn chorister_derived(clocks: EcologyClocks, maint_per_s: f64) -> Pack {
        Pack {
            litter_interval_s: 0.10 * clocks.bio_year_s,
            independence_age_s: 0.50 * clocks.bio_year_s,
            provision_rate_per_s: 1.5 * maint_per_s,
            ..Pack::CHORISTER
        }
    }

    /// The chorister's table (Brief R3).
    pub const CHORISTER: Pack = Pack {
        pack_radius_m: 6.0,
        pack_size: 4,
        arrival_size: 2,
        den_cover_m: 3.0,
        den_radius_m: 4.0,
        pup_feast_m: 10.0,
        pup_travel_age_fraction: 0.5,
        pup_kill_m: 30.0,
        pup_flee_hold_s: 60.0,
        pup_follow_m: 3.0,
        pup_follow_lost_s: 10.0,
        litter_size_max: 4,
        litter_interval_s: 0.10 * YEAR_S,
        independence_age_s: CHORISTER_INDEPENDENCE_S,
        founder_age_min: 1.0,
        founder_age_max: 1.5,
        founder_old_share: 1.0 / 3.0,
        founder_old_age_min: 3.0,
        founder_old_age_max: 4.0,
        provision_reserve_fraction: 0.6,
        provision_rate_per_s: 1.5 * DAILY_CHORISTER / DAY_S,
        provision_efficiency: 0.7,
        chase_give_up_s: 20.0,
        switch_margin: 1.5,
        // STRIKE: the commit distance (`commit_m`, where the rush begins) is where a wolf or a
        // lion leaves its line of approach for the animal itself (MacNulty et al. 2007's
        // attack stage); the stand-off is at the jaw's reach (the probe: from the capsule's
        // middle, a lunge blocked by a ledge or a stem swept short of the prey, 45 of 50
        // strikes on perched bellwings missing by geometry).
        close_in_m: 2.5,
        stand_off_reach_fraction: 0.0,
        // STRIKE-2: the herd a pack leaves, twice the frondgrazer's ring (`Hunker::ring_m`,
        // the kin beside it that stiffen it): a placeholder.
        // PIT: the way out of a pit is looked for within about twice the den radius (a
        // placeholder; the probe's pits were a few metres from the graph).
        pit_search_m: 4.0,
        // PIT-2: a quarter voxel across its line a period while it turns (a placeholder: the
        // bend case's ledge a column off the route held a half voxel's swing, not a quarter's).
        route_swing_voxels: 0.25,
        whelp_at_den: true,
        route_refresh_s: 60.0,
        den_flood_wade_fraction: 0.1,
        route_reach_fraction: 0.8,
        den_search_m: 8.0,
        follow_radius_m: 3.0,
        rest_radius_m: 0.5,
        home_reserve_share: 0.5,
        stalk_margin: 0.7,
        commit_m: 2.5,
        stalk_freeze: true,
        breed_reserve_fraction: 0.6,
        litter_by_condition: true,
        regurgitate_reserve_fraction: CHORISTER_REGURGITATE_RESERVE,
        provision_scramble: true,
        pup_starves_on_empty: true,
        // PACK-TUNE's prey choice, placeholders at the terrarium's scale. Wolves and lions
        // test prey and quit fast on healthy, defended animals; they take the young, the
        // isolated, the wounded and the unaware far more often than their share (Mech 1970,
        // *The Wolf*; MacNulty, Mech & Smith 2007, J. Mammal. 88:595, wolf hunting stages:
        // most encounters end at the approach or the watch; Packer & Ruttan 1988, Am. Nat.
        // 132:159). Kin within 3 m (about two grazer lengths) each take a fifth off, counting
        // four; an aware target half; a wound of w adds 2w; a body in flight in reach is a
        // quarter of one on the ground. Meat counts as the square root of the body (a big
        // carcass feeds the pack longer, not proportionally better); distance halves the
        // score at 6 m (the pack radius). Committed at 0.1 and broken off under 0.05; a
        // target dropped alive is left for 2 min.
        // HERD-PULL's straggler: wolves and lions pick the animal that lags or stands apart
        // from its group (Mech 1970; FitzGibbon 1990, *Anim. Behav.* 39:1116, cheetahs
        // selecting the isolated and the less vigilant Thomson's gazelle). A prey with no
        // herd-mate within 6 m (twice the grazer's 3 m comfort, the pack radius) scores
        // double one with a herd-mate beside it; untuned.
        shun_s: 120.0,
        tactics: crate::Tactics::VEILHOUND,
    };
}

/// **The Veilhound's life history** (LIFE-HISTORY, Wrysk 2026-10-06: "veilhound cubs should
/// be very expensive to birth and to rear. like lions and wolves only have one litter a year").
/// The Cubarium year is the dry-season cycle (5 world days, 10 h at 1×; phase 0 a season's
/// start, the season over phases 0–0.2). Read from wolves and lions:
///
/// - **One litter a year, conceived just after the dry season.** Wolves breed once a year in
///   a short late-winter season and pup in spring, when the ungulates calve (Mech & Boitani
///   2003, *Wolves: Behavior, Ecology, and Conservation*, ch. 2 and 6). The window opens at
///   phase 0.2, as the rains return and the grazers recover, and lasts 0.15 of the year
///   (wolves' oestrus season is about two months).
/// - **Gestation** 0.167 of the year, 6,000 s: the wolf's 63 days of 365 (lions 110).
///   Pregnancy raises upkeep by half ([`CHORISTER_PREGNANCY_UPKEEP`]): late gestation costs
///   a mammal roughly a quarter to a half above maintenance (Robbins 1993, *Wildlife Feeding
///   and Nutrition*).
/// - **Only a breeder in condition conceives**, at 60 % of its reserve cap (the same line it
///   provisions above), and its litter follows that condition, 1 to 4 (wolf and lion litter
///   size and pup survival track prey per adult: Fuller, Mech & Cochrane 2003; Packer et al.
///   1988, "Reproductive success of lions"). A pup's package stays two `body_min` (a litter of
///   four is three quarters of its mother's body).
/// - **Rearing**: a pup stays at the den, fed only by the pack, for 0.6 of the year
///   ([`CHORISTER_INDEPENDENCE_S`], 3 world days): wolf pups travel with the pack from about
///   six months and lion cubs depend on the pride for well over a year. A pup the pack cannot
///   feed starves; wild wolves and lions lose a third to two thirds of their young in a lean
///   year, the provisioning's real cost.
pub const CHORISTER_INDEPENDENCE_S: f64 = 0.50 * YEAR_S;
/// The Veilhound's pregnancy upkeep factor (see [`CHORISTER_INDEPENDENCE_S`]).
pub const CHORISTER_PREGNANCY_UPKEEP: f64 = 1.5;
/// **The Veilhound's regurgitation floor** (PUP): an adult under half its reserve cap eats its
/// meal itself and carries home only once it is back above half. Wolves in poor condition eat
/// at the kill and provision less, and in a lean year the pack's adults keep the food while
/// pups starve (Mech & Boitani 2003, ch. 2; Mech 1977, "Productivity, mortality and population
/// trends of wolves in northeastern Minnesota"); lionesses in poor condition abandon or
/// fail to feed cubs, which die of starvation in lean seasons (Packer et al. 1988; Packer &
/// Pusey 1997). Half the cap sits under the provisioning line (0.6), so an adult above it
/// regurgitates and gives reserve both, between them only regurgitates its fresh meal, and
/// under it gives nothing. Together with [`Pack::provision_scramble`] (wolf pups compete for
/// regurgitated food and the strongest beggar is fed first; lion cubs are displaced at the kill,
/// the smallest starving first: Packer & Pusey 1995) and [`Pack::pup_starves_on_empty`].
pub const CHORISTER_REGURGITATE_RESERVE: f64 = 0.5;

/// A glider's table ([`FounderPhysiology::glider`], F3; the seedporter's numbers are
/// predation-and-flight §3.5, §3.9 and the roster brief's Brief F3, placeholders).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Glider {
    /// The shortest stand whose stem it climbs: the crown top over the support face,
    /// metres. 1.0.
    pub climb_min_stand_m: f64,
    /// Horizontal metres covered per metre of descent in a glide. 2.5.
    pub glide_ratio: f64,
    /// **The glide's speed, × its ground cruise** (GAIT, Wrysk 2026-10-06: it "can glide
    /// like 2x their base speed"): a glide covers this × the lineage's cruise
    /// (`cruise_body_lengths_per_s` × the adult length) a second across. 2.0.
    pub glide_speed_fraction: f64,
    /// What a second gliding costs, × basal upkeep (the whole, upkeep included). 1.2.
    pub glide_cost_factor: f64,
    /// A glide starts only from at least this height over the landing surface, metres.
    /// 1.0.
    pub glide_min_height_m: f64,
    /// **The roost reflex's reach** (F3): at its rest hour, or in a downpour, a grounded
    /// glider driven by its own heuristic walks to the nearest stand it can climb within
    /// this horizontal distance, metres, climbs it and perches in the crown (under it in
    /// a downpour). Twice the browser cone's 2 m range: 4.0.
    #[serde(default = "roost_search_m")]
    pub roost_search_m: f64,
    /// **The fruit search's reach** (roster mechanics fix 4): a hungry grounded glider
    /// driven by its own heuristic, with no fruit at its mouth, walks to the nearest
    /// fruiting stand within this horizontal distance, metres, and climbs it. A
    /// **heuristic world query, not a sense**: the roost reflex's kind of lookup over the
    /// plant layer, read by the body's reflex only; it enters no observation and no brain
    /// input. 8.0.
    #[serde(default = "fruit_search_m")]
    pub fruit_search_m: f64,
    /// **The preferred roost's reach** (backlog §12, Wrysk 2026-10-08: "seedporters should
    /// prefer to roost in vault trees at night, or up top mesas they can reach by climbing
    /// latticevine"): at its rest hour a glider driven by its own heuristic goes to a
    /// vaulttree crown, else to a ledge top it reaches up a latticevine wall, no farther
    /// than this straight-line distance, metres, before it falls back on the nearest
    /// climbable stand (`roost_search_m`). A heuristic world query, not a sense. 0 turns
    /// the preference off. 12.0 (three roost searches).
    #[serde(default = "roost_budget_m")]
    pub roost_budget_m: f64,
    /// **The roost trip's reserve guard** (den rest's `Pack::home_reserve_share`): a
    /// preferred roost is taken only when the trip — walking there at cruise, then the climb
    /// at the climbing pace and cost — costs at most this share of the reserve above the
    /// emergency line (`wake_hunger`). Fraction. 0.5, as den rest.
    #[serde(default = "roost_reserve_share")]
    pub roost_reserve_share: f64,
    /// **A ledge worth roosting on** stands at least this high over the foot of the
    /// latticevine wall it is climbed by, metres. It must also exceed the mature
    /// Veilhound's strike height. 1.0 (the glide's minimum start).
    #[serde(default = "roost_ledge_min_m")]
    pub roost_ledge_min_m: f64,
    /// **NUTS: checking trees** (Wrysk 2026-10-12: "somehow seedporters should know to liek
    /// \"check\" trees and stuff cuz they wont be able to see larvae or nuts from the ground in
    /// a tall vaulttree"): a hungry grounded glider on its heuristic, with no food in sight,
    /// walks to the nearest host plant that may hold food it cannot see
    /// ([`crate::treecheck::may_hold_hidden_food`]: a crowned vaulttree, or a leafy
    /// latticevine for larvae) within this horizontal distance, metres, climbs into its crown
    /// (or goes to the vine's leafy face) and looks. A heuristic world query over the plant layer (a tree
    /// is a big, plain object), not a sense of the food. Real: tamarins and marmosets travel
    /// tens of metres between feeding trees (Garber 1988, *Behaviour* 105). 0 turns the
    /// check off. 16.0 (two fruit searches).
    #[serde(default = "check_search_m")]
    pub check_search_m: f64,
    /// **NUTS: how long it remembers a checked tree**, seconds: whether the tree held food when
    /// it last looked. It does not check an empty one again until that memory lapses, and
    /// goes first to one that held food. Real: tamarins and marmosets revisit known feeding
    /// trees along routes ("trap-lining": Garber 1989, *Am. J. Primatol.* 19). 3600 (an hour,
    /// half a world day; a nut crop rests 2 h).
    #[serde(default = "check_memory_s")]
    pub check_memory_s: f64,
    /// **SP-PROTEIN: how long a check walk may take**, a ratio: a walk to a host is given up
    /// once it has spent this many times the longest route a reflex walk takes to the edge of
    /// its search (`teachers.route_detour` × `check_search_m`) at its own cruise walking
    /// toward it without arriving, and the host is not checked again within the memory; a walk
    /// not walked for that long has lapsed and starts afresh ([`crate::treecheck::walk_bound`]).
    /// A giving-up time that grows with the distance to the patch, as foragers' do (Charnov
    /// 1976, *Theor. Pop. Biol.* 9, the marginal value theorem; coarse). It was unbounded: a
    /// walk ended only on arrival, so a body cornered by its host walked at it for hours.
    /// 2.0 (room for the turns, a press and a climb back down on the way).
    #[serde(default = "check_walk_factor")]
    pub check_walk_factor: f64,
    /// **SP-CRAVE: the nitrogen craving's ceiling** ([`crate::crave::cravings`], scaled down as
    /// the absorbed-N pool fills by `crave_pool_full`; Wrysk 2026-10-14:
    /// "animals normally with have different cravings based on needs"), in `[0, 1]`: held by a
    /// body building tissue past its upkeep (a growing young under `birth_body`, a gestating or
    /// nursing mother, a brood under target) or whose fuel is full over a lagging reserve. It
    /// wins over the energy craving while that is lower: then the food it walks to is the one
    /// that funds the most tissue per second of walking and eating, and with plain fruit in
    /// sight it checks a tree. Real: primates hold protein intake and feed for it (protein
    /// leverage, Felton et al. 2009, *Behav. Ecol.* 20, spider monkeys); lactating and young
    /// callitrichids take more insects. 0.5 (it wins until the energy craving passes half,
    /// stores under a quarter of their room at `crave_energy_low` 0.5); 0: no nitrogen craving.
    #[serde(default = "crave_nitrogen")]
    pub crave_nitrogen: f64,
    /// **SP-CRAVE: fuel this full** (fraction of `fuel_cap` × body) over a reserve under
    /// `crave_reserve_lag` of its cap reads as nitrogen binding: the N-free store is full and
    /// the N-funded one is not. 0.9.
    #[serde(default = "crave_fuel_full")]
    pub crave_fuel_full: f64,
    /// **SP-CRAVE: a reserve this far under its cap** (fraction of `reserve_cap` × body) lags,
    /// with fuel at `crave_fuel_full`. 0.75.
    #[serde(default = "crave_reserve_lag")]
    pub crave_reserve_lag: f64,
    /// **SP-CRAVE: the energy craving** rises from 0 at this fullness of its combined fuel and
    /// reserve room to 1 empty (and is 1 with its emergency latch on); craving energy, the
    /// food it walks to is the one it absorbs the most of per second of walking and eating.
    /// 0.5; 0: no energy craving.
    #[serde(default = "crave_energy_low")]
    pub crave_energy_low: f64,
    /// **CRAVE-POOL: the absorbed-N pool this full stills the nitrogen craving** (fraction of
    /// the pool's ceiling, `n_pool_cap · n_tissue · body`; Wrysk 2026-10-14, "your
    /// recommendations sound fine"). The craving is `crave_nitrogen` with the pool empty,
    /// falling linearly to 0 at this fill: N absorbed and still unbuilt waits for carbon, so a
    /// body holding it is short of energy to build, not of nitrogen (under the constant
    /// craving, 19 % of a seedporter's absorbed N decayed unbuilt while it walked to trees past
    /// fruit). Animals regulate protein intake against their free amino-acid and labile
    /// protein status, feeding for it when that runs low (Simpson & Raubenheimer 2012, *The
    /// Nature of Nutrition*; Felton et al. 2009). 0.25 (a quarter of the pool's ceiling funds
    /// 1.25 % of body in tissue); 0: the pool is not read (the craving is the ceiling).
    #[serde(default = "crave_pool_full")]
    pub crave_pool_full: f64,
}

fn roost_search_m() -> f64 {
    4.0
}

fn roost_budget_m() -> f64 {
    Glider::SEEDPORTER.roost_budget_m
}

fn roost_reserve_share() -> f64 {
    Glider::SEEDPORTER.roost_reserve_share
}

fn roost_ledge_min_m() -> f64 {
    Glider::SEEDPORTER.roost_ledge_min_m
}

fn fruit_search_m() -> f64 {
    8.0
}

fn check_search_m() -> f64 {
    Glider::SEEDPORTER.check_search_m
}

fn check_memory_s() -> f64 {
    Glider::SEEDPORTER.check_memory_s
}

fn check_walk_factor() -> f64 {
    Glider::SEEDPORTER.check_walk_factor
}

fn crave_nitrogen() -> f64 {
    Glider::SEEDPORTER.crave_nitrogen
}

fn crave_fuel_full() -> f64 {
    Glider::SEEDPORTER.crave_fuel_full
}

fn crave_reserve_lag() -> f64 {
    Glider::SEEDPORTER.crave_reserve_lag
}

fn crave_energy_low() -> f64 {
    Glider::SEEDPORTER.crave_energy_low
}

fn crave_pool_full() -> f64 {
    Glider::SEEDPORTER.crave_pool_full
}

impl Glider {
    /// The seedporter's table (predation-and-flight §3.5, §3.9; Brief F3; placeholders):
    /// climbs stands from 1 m, glides from 1 m at 2.5 : 1 and 2 × its cruise for 1.2 × basal.
    pub const SEEDPORTER: Glider = Glider {
        climb_min_stand_m: 1.0,
        glide_ratio: 2.5,
        glide_speed_fraction: 2.0,
        glide_cost_factor: 1.2,
        glide_min_height_m: 1.0,
        roost_search_m: 4.0,
        fruit_search_m: 8.0,
        roost_budget_m: 12.0,
        roost_reserve_share: 0.5,
        roost_ledge_min_m: 1.0,
        check_search_m: 16.0,
        check_memory_s: 3600.0,
        check_walk_factor: 2.0,
        crave_nitrogen: 0.5,
        crave_fuel_full: 0.9,
        crave_reserve_lag: 0.75,
        crave_energy_low: 0.5,
        crave_pool_full: 0.25,
    };
}

impl GutSeeds {
    /// The seedporter's gut (F3; placeholders): a tenth of a fruit's organic matter is
    /// seed, voided a quarter hour after the meal (small frugivores hold a meal 10–60
    /// min).
    pub const SEEDPORTER: GutSeeds = GutSeeds {
        seeds_per_fruit_organic: 0.1,
        gut_transit_s: 900.0,
    };
}

/// A frugivore's gut seeds ([`FounderPhysiology::gut_seeds`], F3).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GutSeeds {
    /// Seed organic matter per unit of fruit organic matter eaten: the share of a fruit
    /// meal that is the source species' seeds, carried in the gut (counted out of the
    /// fruit, not invented).
    pub seeds_per_fruit_organic: f64,
    /// Seconds from a meal until its seeds are voided at the body's current face.
    pub gut_transit_s: f64,
}

/// **An amphibious body's table** ([`FounderPhysiology::amphibious`], AMPHIBIOUS-SNAIL,
/// Wrysk 2026-10-06): out of water it runs a **drying clock**, 0 hydrated to 1 full, and
/// it may step onto ground wet enough. "In water" is the water-bound rule's own zone:
/// standing water within [`FounderPhysiology::water_margin_m`] of its face. There the clock
/// falls at `rehydrate_per_s`; out of it the clock rises at `1 / T(m)` per second, `T`
/// running linearly from `dry_ground_s` on bone-dry ground (pore fill `m` = 0) to
/// `wet_ground_s` on saturated ground (`m` = 1), times `day_drying_factor` while the
/// sun is up and `rain_drying_factor` while it rains. Past 1 it is **desiccated** (it cannot
/// feed); at `lethal_fraction` it dies ([`crate::Departure::Desiccation`]).
///
/// The defaults are a 19 cm apple-snail-sized body (Pomacea maculata reaches 15 cm and
/// crawls out at night to lay; Lymnaea and land snails tolerate the loss of a third to a
/// half of their water). Real active snails on dry substrate reach that loss in about
/// 8 h, and on saturated ground in about 3 days; they refill in about an hour of water.
/// The world's day is 2 h ([`DAY_S`]), so each real time is taken at the world's day:
/// 8 h → 40 min, 72 h → 6 h, 1 h → 5 min. Plausible, untuned.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Amphibious {
    /// The switch: `false` keeps the water-bound rule (no land, no clock), the arm the
    /// check compares against. Not a number, so it has no registry row.
    pub on_land: bool,
    /// Seconds the clock takes to fill on bone-dry ground (pore fill 0), at night, dry
    /// weather.
    pub dry_ground_s: f64,
    /// Seconds the clock takes to fill on saturated ground (pore fill 1, or a film of
    /// water on the face).
    pub wet_ground_s: f64,
    /// Clock fraction recovered per second in water.
    pub rehydrate_per_s: f64,
    /// The least ground moisture (the face voxel's pore fill, 0..1; a face under any
    /// standing water reads 1) a step onto a face out of water needs.
    pub step_moisture_min: f64,
    /// Its heuristic heads for water once the clock passes this, at night or in rain.
    pub return_fraction: f64,
    /// ... and this by day in dry weather: the activity bias that keeps it near water in
    /// the sun.
    pub day_return_fraction: f64,
    /// The clock runs this many times faster while the sun is up (daylight at or above
    /// the day line).
    pub day_drying_factor: f64,
    /// ... and this many times as fast while rain falls (0: no drying in rain).
    pub rain_drying_factor: f64,
    /// It dies of desiccation when the clock reaches this (between 1 and this it is
    /// desiccated: no feeding, heading for water).
    pub lethal_fraction: f64,
    /// How far its return reflex looks for water, metres (a world query, not a sense).
    pub water_search_m: f64,
    /// Length of a held wander leg when thirsty ashore with no reachable water, metres.
    /// 0 disables the wander. A blocked leg is abandoned by the usual walk shun rule.
    #[serde(default = "default_water_wander_leg_m")]
    pub water_wander_leg_m: f64,
    /// A looming shadow or a threat's tremor makes it **retract** for this long, seconds:
    /// it stops and closes, eating nothing.
    pub retract_hold_s: f64,
    /// While retracted a hit on it is reduced by this, on top of its armour: slower to
    /// eat, not immune.
    pub retract_armour: f64,
    /// **The roam drive** (SNAIL-FIX): at night, in rain and for `roam_after_rain_s` after
    /// it, an awake body that is not thirsty and not feeding where it stands walks out
    /// onto wet ground ([`step_moisture_min`](Amphibious::step_moisture_min)) within this
    /// many metres, toward the land face with the most film in reach ([`crate::Food::Film`],
    /// the plant layer's land-wet film), or, in water with none in reach, to the nearest
    /// wet land face. A heuristic world query, as the water reflex is. 0: no roam.
    #[serde(default = "default_roam_search_m")]
    pub roam_search_m: f64,
    /// ... and the roam hours last this long after rain stops, seconds.
    #[serde(default = "default_roam_after_rain_s")]
    pub roam_after_rain_s: f64,
    /// **Eggs on land** (SNAIL-LAND, Wrysk 2026-10-06; [`EggSite::Shore`]): the egg face is
    /// out of standing water and within this horizontal distance, metres, of a column whose
    /// highest support face at or below the egg face holds standing water. Apple snails
    /// (*Pomacea*) lay above the waterline beside it, out of reach of aquatic egg predators.
    #[serde(default = "default_egg_water_max_m")]
    pub egg_water_max_m: f64,
    /// ... at most this far above that water's surface, metres (how far it climbs).
    #[serde(default = "default_egg_climb_max_m")]
    pub egg_climb_max_m: f64,
    /// ... on ground of this pore fill or more (its [`ground_moisture`]).
    #[serde(default = "default_egg_moisture_min")]
    pub egg_moisture_min: f64,
    /// **The egg's risks**: a shore egg under standing water this long, seconds, without a
    /// break drowns (to the litter of its face). *Pomacea* eggs survive a day or two under
    /// water and fail after four or five of a two-week incubation.
    #[serde(default = "default_egg_drown_s")]
    pub egg_drown_s: f64,
    /// ... and one on ground drier than this pore fill ...
    #[serde(default = "default_egg_dry_moisture")]
    pub egg_dry_moisture: f64,
    /// ... for this long, seconds, without a break dries out (to the litter of its face).
    #[serde(default = "default_egg_dry_s")]
    pub egg_dry_s: f64,
    /// **The trip's reach** (SNAIL-LAND-2): how far, metres, a ready layer looks for a shore
    /// egg face it can afford and whose nest is not crowded (a world query, as the water
    /// reflex's). Before SNAIL-LAND-2 the trip looked only as far as `roam_search_m`, and a
    /// layer in mid-pond held its full reserve and its eggs.
    #[serde(default = "default_egg_search_m")]
    pub egg_search_m: f64,
    /// **The giving-up density** (SNAIL-LAND-2, Charnov's marginal value rule): a grazer
    /// that wants food and stands on a face holding less film than this share of one site's
    /// underwater film capacity (`film_capacity_per_m2 · voxel_m²`) walks to a richer face
    /// within `graze_search_m` (in water at any hour; out of water only in its roam hours).
    /// Read on the edible film, above the grazing refuge (TASTE), as the snail's taste and
    /// the graze target's per-snail worth (`graze_worth`) are: a face grazed to its refuge
    /// tastes of nothing and is left in any case; this leaves a patch poorer than richer
    /// ones in reach before it is bare. 0: off (it stays on any film it tastes).
    #[serde(default = "default_graze_give_up")]
    pub graze_give_up: f64,
    /// ... a face worth the walk holds at least this share of a site's capacity per snail
    /// standing on it (itself counted) ...
    #[serde(default = "default_graze_worth")]
    pub graze_worth: f64,
    /// ... within this horizontal distance, metres.
    #[serde(default = "default_graze_search_m")]
    pub graze_search_m: f64,
}

const fn default_water_wander_leg_m() -> f64 {
    2.0
}

fn default_egg_search_m() -> f64 {
    Amphibious::RIPPLE_SNAIL.egg_search_m
}

fn default_graze_give_up() -> f64 {
    Amphibious::RIPPLE_SNAIL.graze_give_up
}

fn default_graze_worth() -> f64 {
    Amphibious::RIPPLE_SNAIL.graze_worth
}

fn default_graze_search_m() -> f64 {
    Amphibious::RIPPLE_SNAIL.graze_search_m
}

fn default_egg_water_max_m() -> f64 {
    Amphibious::RIPPLE_SNAIL.egg_water_max_m
}

fn default_egg_climb_max_m() -> f64 {
    Amphibious::RIPPLE_SNAIL.egg_climb_max_m
}

fn default_egg_moisture_min() -> f64 {
    Amphibious::RIPPLE_SNAIL.egg_moisture_min
}

fn default_egg_drown_s() -> f64 {
    Amphibious::RIPPLE_SNAIL.egg_drown_s
}

fn default_egg_dry_moisture() -> f64 {
    Amphibious::RIPPLE_SNAIL.egg_dry_moisture
}

fn default_egg_dry_s() -> f64 {
    Amphibious::RIPPLE_SNAIL.egg_dry_s
}

fn default_roam_search_m() -> f64 {
    Amphibious::RIPPLE_SNAIL.roam_search_m
}

fn default_roam_after_rain_s() -> f64 {
    Amphibious::RIPPLE_SNAIL.roam_after_rain_s
}

impl Amphibious {
    /// The ripple-snail's table (see the type's note for the real-snail derivation).
    pub const RIPPLE_SNAIL: Amphibious = Amphibious {
        on_land: true,
        // 8 h real at the 12x world day.
        dry_ground_s: 2400.0,
        // 72 h real at the 12x world day.
        wet_ground_s: 21600.0,
        // A full refill in ~1 h real: 5 min of world time.
        rehydrate_per_s: 1.0 / 300.0,
        // Below about field capacity a big snail's foot dries on the substrate: it keeps to
        // damp ground (a third of pore capacity), and to water films.
        step_moisture_min: 0.33,
        // Real snails turn back well before damage: at half the clock.
        return_fraction: 0.5,
        // By day in the open it barely leaves the water.
        day_return_fraction: 0.1,
        // Sun and low daytime humidity roughly triple evaporation from a mantle.
        day_drying_factor: 3.0,
        // No net loss in rain: snails roam in it.
        rain_drying_factor: 0.0,
        // A quarter of the clock past full is the harm window before death.
        lethal_fraction: 1.25,
        // Its own short world: a few metres of a pond's margin.
        water_search_m: 4.0,
        water_wander_leg_m: default_water_wander_leg_m(),
        // A snail stays in its shell some seconds after a shadow passes.
        retract_hold_s: 8.0,
        // A closed shell and operculum halve a hit.
        retract_armour: 0.5,
        // A night's crawl of a big snail is some metres; it looks over a stride of its
        // pond's bank at a time.
        roam_search_m: 1.5,
        // Snails stay out a couple of real hours after rain: 10 min of world time.
        roam_after_rain_s: 600.0,
        // Apple snails lay a few centimetres to about half a metre above the waterline on
        // stems, banks and walls beside the water (Hayes et al. 2015; Cowie 2002): half a
        // metre from the water, up to half a metre above it.
        egg_water_max_m: 0.5,
        egg_climb_max_m: 0.5,
        // Damp ground: over the step minimum, under drained soil's field capacity (0.65).
        egg_moisture_min: 0.5,
        // The clutch incubates 300 s (the shredder's); *Pomacea* eggs (two weeks) take a
        // day or two under water and fail after four or five: about 0.3 of incubation.
        egg_drown_s: 90.0,
        // The calcareous clutch resists drying (it is laid in air) but fails below about
        // 50 % air humidity over days: ground drier than the step minimum for 0.4 of the
        // incubation.
        egg_dry_moisture: 0.33,
        egg_dry_s: 120.0,
        // Its own short world, as the water reflex's: a few metres of a pond's margin.
        egg_search_m: 4.0,
        // A grazed face at under a third of the bed's capacity is left for one holding at
        // least half of it, within a metre (about five body lengths), both read on the film
        // above the grazing refuge (a tenth). Plausible, untuned: below a fresh bed.
        graze_give_up: 0.3,
        graze_worth: 0.5,
        graze_search_m: 1.0,
    };

    /// The clock's rise per second out of water on ground of moisture `m` (0..1), before
    /// the day and rain factors.
    pub fn drying_per_s(&self, m: f64) -> f64 {
        let m = if m.is_finite() { m.clamp(0.0, 1.0) } else { 0.0 };
        let t = self.dry_ground_s + (self.wet_ground_s - self.dry_ground_s) * m;
        if t > 0.0 { 1.0 / t } else { f64::INFINITY }
    }
}

/// A flyer's table ([`FounderPhysiology::flight`], F1; the bellwing's numbers are
/// predation-and-flight §3.3, §3.9, placeholders).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Flight {
    /// Wingspan, metres: the collision sphere's diameter (air is any cell not solid and
    /// not water; the body is a sphere of radius `span_m / 2`). Bellwing 0.375.
    pub span_m: f64,
    /// **The ceiling**: the most the body's base may stand above the support face below
    /// its column, metres. Bellwing 2.5.
    pub band_max_m: f64,
    /// Cost of a second airborne at cruise, × basal upkeep. Bellwing 4.
    pub flight_factor: f64,
    /// Cost of a second hovering (forward 0), × basal upkeep. Bellwing 5.
    pub hover_factor: f64,
    /// Lift work paid going up, organic units per metre climbed per unit of body. Descent
    /// is free.
    pub climb_work_per_m: f64,
    /// A takeoff costs this many seconds of flight. Bellwing 1.
    pub takeoff_s: f64,
    /// The speed cap inside a crown's foliage layers, × the open-air cap. 0.5.
    pub foliage_speed_factor: f64,
    /// `R₀` of the shower cost: flight costs × `(1 + rain rate / this)`, with rain
    /// measured in metres per game second.
    pub shower_rain_reference_m_per_s: f64,
    /// The vertical speed at full `lift` (either way), × the cruise speed. Bellwing 0.5:
    /// half a metre a second, a full band (2.5 m) in five seconds.
    #[serde(default = "half")]
    pub lift_speed_fraction: f64,
    /// **An egg needs room to fly from**: a flyer lays only on a face with at least this
    /// clear over its hatchling's body (the hatchling's disc, `body_min`'s height),
    /// metres. Bellwing 1.0, derived from the hatchling's flight clearance: the hover-sip
    /// teacher treats cover closer than `bellwing_roost_ceiling` (0.4) × `band_max_m`
    /// (2.5) = 1.0 m over its body as low (it neither climbs toward it nor over a wall
    /// under it), so a hatchling with 1.0 m clear sees open sky and climbs out.
    #[serde(default = "egg_headroom")]
    pub egg_headroom_m: f64,
    /// A flyer lays only where the air over the face reaches the **open air** (the
    /// largest connected region of air under its band, a point body); that region is
    /// rebuilt from the terrain at most this often, seconds. A placeholder: 600.
    #[serde(default = "egg_air_refresh")]
    pub egg_air_refresh_s: f64,
    /// **Rain grounds it** (backlog §12, Wrysk 2026-10-08: "rain should ground bellwings"):
    /// At or above this rain rate, metres per game second, a flyer aloft comes down (up under
    /// reachable cover overhead, else down onto what is below). A perched one does not take off
    /// or sip until the rate falls under this less `rain_ground_hysteresis_m_per_s`. A downpour
    /// grounds it whatever the rate (§3.8). The default is 20 mm per game hour.
    #[serde(default = "rain_ground")]
    pub rain_ground_m_per_s: f64,
    /// How far under `rain_ground_m_per_s` the rain must fall before a rain-grounded flyer
    /// flies again, metres per game second. 5 mm per game hour.
    #[serde(default = "rain_ground_hysteresis")]
    pub rain_ground_hysteresis_m_per_s: f64,
    /// **Looking for a nest** (VINE-C, [`EggSite::Vine`]): a flyer ready to lay with no vine
    /// face in reach flies to the nearest latticevine-covered wall face within this many
    /// metres (level distance, within its band) that would take its clutch; with none, its
    /// own steering goes on and it keeps its clutch. Bellwing 4.0: the range it sees a
    /// flower's near-IR at (`SenseTable::light_m`), a wall of vine being no harder to see.
    #[serde(default = "nest_search")]
    pub nest_search_m: f64,
    /// **FLUSH** (HUNT-ESCAPE, Wrysk 2026-10-10, role call 8 B: "bellwing would be able to
    /// react very quickly, so catching one shouldnt be all that easy"; [`crate::flush`]): an
    /// awake flyer that senses a body that hunts it looming — a strike begun on it within its
    /// `senses.loom_m`, or a hunter closing on it there — takes off this long after, seconds.
    /// Bellwing 0.05 (one tick): an insect's startle escape is tens of milliseconds. 0: at once.
    #[serde(default = "flush_reaction")]
    pub flush_reaction_s: f64,
    /// ...and bursts away from the threat's line at this × its cruise speed. Bellwing 3 (3 m/s,
    /// 24 body lengths a second, a moth's dash). 0: no flush at all.
    #[serde(default = "flush_speed")]
    pub flush_speed_factor: f64,
    /// ...rising at this × the burst's speed, × its speed. Bellwing 0.5.
    #[serde(default = "flush_climb")]
    pub flush_climb_fraction: f64,
    /// ...for this long, seconds. Bellwing 0.3: about a metre.
    #[serde(default = "flush_burst")]
    pub flush_burst_s: f64,
    /// After the burst it flies on away from the threat, climbing, neither sipping nor
    /// landing by choice, until this long after the takeoff, seconds. Bellwing 3: three metres
    /// at cruise, out of a Veilhound's reach before it may come down again.
    #[serde(default = "flush_hold")]
    pub flush_s: f64,
}

fn flush_reaction() -> f64 {
    Flight::BELLWING.flush_reaction_s
}

fn flush_speed() -> f64 {
    Flight::BELLWING.flush_speed_factor
}

fn flush_climb() -> f64 {
    Flight::BELLWING.flush_climb_fraction
}

fn flush_burst() -> f64 {
    Flight::BELLWING.flush_burst_s
}

fn flush_hold() -> f64 {
    Flight::BELLWING.flush_s
}

fn nest_search() -> f64 {
    Flight::BELLWING.nest_search_m
}

fn rain_ground() -> f64 {
    Flight::BELLWING.rain_ground_m_per_s
}

fn rain_ground_hysteresis() -> f64 {
    Flight::BELLWING.rain_ground_hysteresis_m_per_s
}

fn half() -> f64 {
    0.5
}

fn egg_headroom() -> f64 {
    Flight::BELLWING.egg_headroom_m
}

fn egg_air_refresh() -> f64 {
    Flight::BELLWING.egg_air_refresh_s
}

impl Flight {
    /// The bellwing's table (predation-and-flight §3.3, §3.9; placeholders).
    pub const BELLWING: Flight = Flight {
        span_m: 0.375,
        band_max_m: 2.5,
        flight_factor: 4.0,
        hover_factor: 5.0,
        // Lift work: raising a body 1 m at a muscle efficiency of 0.25 costs g / 0.25 ≈
        // 39 J/kg, against an insect's hover at about 300 W/kg. Scaled to this model's
        // hover (5 × the basal 0.001 body/s), a metre climbed costs 0.005 × 39 / 300 ≈
        // 6.5e-4 of the body: at the full lift (0.5 m/s) about 6 % on top of a hover.
        climb_work_per_m: 6.5e-4,
        takeoff_s: 1.0,
        foliage_speed_factor: 0.5,
        // Heavy rain (10 mm/h) doubles the cost of a second aloft.
        shower_rain_reference_m_per_s: 10.0 / 1000.0 / 3600.0,
        lift_speed_fraction: 0.5,
        egg_headroom_m: 1.0,
        egg_air_refresh_s: 600.0,
        rain_ground_m_per_s: 20.0 / 1000.0 / 3600.0,
        rain_ground_hysteresis_m_per_s: 5.0 / 1000.0 / 3600.0,
        nest_search_m: 4.0,
        flush_reaction_s: 0.05,
        flush_speed_factor: 3.0,
        flush_climb_fraction: 0.5,
        flush_burst_s: 0.3,
        flush_s: 3.0,
    };
}

/// Where an egg-laying lineage lays ([`FounderPhysiology::egg_site`], roster R2b).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EggSite {
    /// On a face whose litter is over the rule's `litter_min`: the litter it lives in.
    Litter,
    /// On a face holding glassfilm (the ripple-snail).
    Film,
    /// **At the fungus** (the capgnawer, 2026-10-05; proposal §3.1E): on a face within
    /// [`crate::Reproduction::egg_fungus_radius_m`] of a fungus holding cap tissue, so the
    /// young hatch at their food and recruitment follows the fungus.
    Fungus,
    /// **On land by the water** (SNAIL-LAND, the ripple-snail; Wrysk 2026-10-06: "snails
    /// should lay eggs on land"): on a face out of standing water near the water's edge,
    /// on moist ground, by its lineage's [`Amphibious`] shore knobs. A lineage with no
    /// amphibious table finds no such face.
    Shore,
    /// **In the vines** (VINE-C, Wrysk 2026-10-09: "bellwings can also nest in the vines. they
    /// cant nest on bloomcrowns."): on a latticevine-covered wall face the body clings to or
    /// touches (within its mouth's reach), with room for its hatchling to cling there
    /// ([`Flight::egg_headroom_m`] clear over it, in the open air). The eggs lie on the face
    /// and the young hatch clinging to it. A lineage that does not fly finds no such face; a
    /// bloomcrown is never one.
    Vine,
}

/// How a fresh world is founded with a lineage ([`FounderPhysiology::founding`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Founding {
    /// `founding_count` living bodies, placed by [`FounderPhysiology::founding_site`].
    Bodies,
    /// `founding_count` **clutches** buried on faces where its prey stand (§2.9, §2.13:
    /// the lanternjaw's egg bank); no adults. A count of 0 is the no-egg-bank control.
    Clutches,
    /// `founding_count` **packs** (roster R3, the chorister): each `pack_size` adults
    /// ([`Pack`]) with one pack id, the first the breeder, around a covered den.
    Pack,
    /// **One per host** (COLONY C3, the tree-guard colony, colony plan §4): a colony of
    /// `fauna.colony.world_found_workers` on every crowned vaulttree and every uncovered big
    /// latticevine ([`crate::Fauna::found_colonies`]) while `fauna.colony.found_per_host` is
    /// on; `founding_count` is not read.
    PerHost,
    /// **A counted lineage** (RS-SEAMS, the rimling): it never has an animal body. Its eggs
    /// are counts per soil cell ([`crate::rimling_eggs::EggBank`]), its young counts on host
    /// plants (the larva field), its flying adults pods ([`crate::pods::PodField`]). The
    /// generic body placement ([`crate::Fauna`]'s arrival), the founding's body, pack and
    /// clutch paths and a parent's laying all refuse it; its own founding places counts, not
    /// bodies (a later package). `founding_count` 0 by default.
    Pods,
}

/// Where a founding body goes ([`FounderPhysiology::founding_site`]). Both read the
/// lineage's own walkable components and the food its mouth reaches from each
/// (`cubarium_voxel_sim::habitat::lineage_food`), and take founders into a component only
/// while its stock covers the founding hours of upkeep for every one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoundingSite {
    /// The littershredder's: dry open soil away from the stands, a starter tile of leaf
    /// litter laid under each body first, in a component where a living producer of its
    /// renewable food is rooted.
    LitterBed,
    /// The browser's: a face from which its mouth reaches a stocked layer of a stand its
    /// diet accepts, in a component holding at least two such stands.
    AtFood,
    /// A flyer's (F1, the bellwing): perched on a dry support face within its fan's range
    /// (horizontally) of a nectar source — a bloomcrown past its seedling profile or a
    /// latticevine-covered face. Walkable components do not enter it.
    NearNectar,
}

/// A carnivore's numbers (`design/predation-and-flight-2026-09-28.md` §2.12, every one
/// a placeholder for `design/backlog.md`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hunter {
    /// Its **prey list**, by [`Founder::index`]: the lineages whose bodies it strikes.
    pub prey: [bool; Founder::COUNT],
    /// A hit adds `strike_power × (S_pred / S_prey) × (1 − armour)` to the prey's wound
    /// (§2.4).
    pub strike_power: f64,
    /// The **size window**: a prey body at most this × its own (§2.1). The window follows
    /// its own body, so a juvenile takes juvenile prey.
    pub prey_max_ratio: f64,
    /// **Prey worth its while** (ARRIVAL-2, 2026-12-03): a prey body smaller than this ×
    /// the hunter's own **adult** body is not prey for it ([`Hunter::worth_hunting`]),
    /// wherever the choice is made: the strike's prey test ([`crate::is_prey_of`]), the
    /// Veilhound's choice of a target, and the prey yield its arrival readiness counts.
    /// Measured in physical size (structure, [`FounderPhysiology::size`]) as the size window
    /// is, so rescaling a lineage's demand never changes what is prey. Dimensionless; 0: no
    /// minimum (the lanternjaw and the seedporter). The Veilhound 0.05: under 0.05 of its
    /// adult structure, which leaves the bellwing (a fiftieth of it) off its list and keeps
    /// the seedporter, the lanternjaw, the frondgrazer and the loftstrider on it. Carrion on
    /// the ground is not prey: a hunter still eats what it finds.
    #[serde(default)]
    pub prey_min_body_ratio: f64,
    /// The strike capsule's reach ahead of the jaw, × its current length.
    pub strike_reach_length_fraction: f64,
    /// The jaw band `[0, jaw_band_height_fraction × height]` over its standing surface.
    pub jaw_band_height_fraction: f64,
    /// Rearing and jumping reach above the standing surface, metres. The strike uses
    /// the larger of this and the ordinary jaw band. 0 disables the extra reach.
    #[serde(default)]
    pub vertical_reach_m: f64,
    /// The jaw's point: the nose, this × its current length ahead of its centre (half).
    pub jaw_forward_length_fraction: f64,
    /// Fraction of a flyer's looming range at which this hunter's strike is visible.
    /// Dimensionless [0, 1]: 1 is a plain whole-body lunge, smaller gives a short arm
    /// grab less warning, and 0 gives no strike warning.
    /// Only the strike is scaled: an approaching body's ordinary looming is unchanged.
    #[serde(default = "strike_warning_neutral")]
    pub strike_warning_scale: f64,
    /// The three phases, seconds (§2.3): a crouch, the lunge, and the recovery in which it
    /// cannot strike and moves at half speed.
    pub windup_s: f64,
    pub lunge_s: f64,
    pub recovery_s: f64,
    /// The strike's cost, in **seconds of its awake upkeep**, paid at the lunge, hit or
    /// miss.
    pub strike_cost_s: f64,
    /// A lit lure's cost, × its awake upkeep (§2.12: "doubles its burn").
    pub lure_power: f64,
    /// **Its taste in prey** (LANTERNJAW-DIET, Wrysk 2026-10-10: "bellwings and capgnawers
    /// should be the main prey"), by [`Founder::index`]: the attack chance on a prey of that
    /// lineage is multiplied by this ([`crate::attack_chance`]), dimensionless in `[0, 1]`.
    /// All 1: no preference beyond profitability and the search image.
    #[serde(default = "ones_by_founder")]
    pub prey_weight: [f64; Founder::COUNT],
    /// **Young only**, by [`Founder::index`] (LANTERNJAW-DIET: "occasionally a juvenile
    /// seedporter or frondgrazer"): a prey of that lineage at or past its `birth_body` is
    /// out of range, whatever the size window says. Switches, so no registry row.
    #[serde(default)]
    pub prey_juveniles_only: [bool; Founder::COUNT],
    /// **Ashore only**, by [`Founder::index`] (LANTERNJAW-DIET: "snails can be eaten when
    /// ashore"): a prey of that lineage is taken only while it is out of water
    /// ([`crate::Mobility::ashore`], an amphibious body's last tick), never in it.
    /// Switches, so no registry row.
    #[serde(default)]
    pub prey_ashore_only: [bool; Founder::COUNT],
    /// **Bodies block** (VH-TACTICS, behaviour-AI §11.4; a switch, no registry row): its
    /// lunge contacts the first body along the jaw's sweep. A body before the prey that the
    /// strike takes (on its list, in its window) takes it; any other — an adult loftstrider
    /// between a hound and a calf, a packmate — blocks it. On for the Veilhound; off (today's)
    /// for the rest, whose strike meets only its prey (the frondgrazer's HERD cover is its own
    /// knob).
    #[serde(default)]
    pub lunge_blocks: bool,
    /// **It leaves its own lineage's dead** (BONDS stage 1, Wrysk 2026-12-04: "hounds dont eat
    /// hounds"; a switch): a dead body of its own lineage is no meal, no carcass it knows and
    /// nothing it caches ([`FounderPhysiology::dead_left`]). The body stays
    /// ordinary remains for every other eater. On for the Veilhound; off for the rest.
    #[serde(default)]
    pub leaves_own_dead: bool,
}

fn ones_by_founder() -> [f64; Founder::COUNT] {
    [1.0; Founder::COUNT]
}

fn strike_warning_neutral() -> f64 {
    1.0
}

/// [`FounderPhysiology::arrival_effort`] of every lineage but the Veilhound: eco_lint's and
/// the pyramid tool's 0.3 of cruise motor while awake.
pub const DEFAULT_ARRIVAL_EFFORT: f64 = 0.3;

fn default_arrival_effort() -> f64 {
    DEFAULT_ARRIVAL_EFFORT
}

/// **The smallest viable group** of each lineage ([`FounderPhysiology::arrival_group`],
/// the parent's defaults, knobs): the frondgrazer a herd of 6; the bellwing 9 (a quarter of
/// the wide, d96 and 512 presets' 36); the lanternjaw 2 clutches (ARRIVAL-2). The
/// littershredder, ripple-snail, capgnawer and seedporter 4 (ARRIVAL-3, were 2: a group of
/// 2 ended at one death and left the world empty for hours). The Veilhound 1 group, its
/// [`Pack::arrival_size`] bodies (VH-PAIR, Wrysk 2026-12-07: one pair arrives, "a pair is
/// fine"). The loftstrider (founded per world) and those not on the roster: 0, the
/// founding count. With `fauna.founding.arrival.fill` on, more than this arrive when the
/// supply carries them, up to the founding count.
pub fn arrival_group_of(founder: Founder) -> usize {
    match founder {
        Founder::Browser => 6,
        Founder::Bellwing => 9,
        Founder::Blind | Founder::Capgnawer | Founder::RippleSnail | Founder::Seedporter => 4,
        Founder::Lanternjaw => 2,
        Founder::Chorister => 1,
        Founder::Rimling => 200,
        Founder::Skewgaze => 2,
        Founder::Loftstrider | Founder::Colony | Founder::Colonist => 0,
    }
}

/// [`FounderPhysiology::arrival_effort`] of each lineage. The Veilhound's reproduces its
/// measured spend (design/7_Research/food-pyramid-2026-12-03.md: about 22.7 kg a year a
/// body): on the wide preset its config upkeep is 11.25 kg a year and each unit of effort
/// adds 7.73 kg of movement (the pyramid tool at effort 0 and 1), so (22.7 − 11.25) / 7.73
/// = 1.48, about five times the 0.3 that costed it at 13.6.
pub fn arrival_effort_of(founder: Founder) -> f64 {
    match founder {
        Founder::Chorister => 1.48,
        _ => DEFAULT_ARRIVAL_EFFORT,
    }
}

impl Hunter {
    /// Vertical strike extent over the hunter's support, metres.
    pub fn strike_height_m(&self, geometry: &Body) -> f64 {
        self.vertical_reach_m.max(self.jaw_band_height_fraction * geometry.height_m)
    }

    /// **Whether a prey of physical size `prey_size` is worth this hunter's while**
    /// ([`Hunter::prey_min_body_ratio`]): at least the ratio × `own_adult_size`, the size of
    /// the hunter lineage's `core.body_max`. Both sizes are structure
    /// ([`FounderPhysiology::size`]). The one test both the strike's prey choice and arrival
    /// readiness's prey yield use, so what admits a hunter is what it will hunt.
    pub fn worth_hunting(&self, prey_size: f64, own_adult_size: f64) -> bool {
        prey_size >= self.prey_min_body_ratio * own_adult_size
    }

    /// The lanternjaw's table (§2.12): power 0.7, window 1.5, reach 0.6 L over the jaw
    /// band 0.6 H, windup 0.15 s, lunge 0.25 s, recovery 3 s, a strike at 100 s of awake
    /// upkeep, and the lure at its awake upkeep.
    pub const LANTERNJAW: Hunter = Hunter {
        // Shredder, grazer and (roster R1) the capgnawer; the size window decides. The
        // loftstrider (4) is on no list until the chorister.
        // The ripple-snail (5) and the bellwing (6) since the detritus web D2 (Wrysk
        // 2026-10-05: "lanternjaws can eat snails"; a bellwing "if they catch one on the
        // ground or in reach"): the bellwing only at rest ([`crate::is_prey_of`]).
        // The seedporter (7, F3) is on it, but only while grounded ([`crate::is_prey_of`]).
        // The chorister (8, roster R3) is on no lanternjaw's list.
        //
        // LANTERNJAW-DIET (Wrysk 2026-10-10: "bellwings and capgnawers should be the main
        // prey. they can eat shredders too. occasionally a juvenile seedporter or frondgrazer.
        // snails can be eaten when ashore."): the list stays; the grazer and the seedporter
        // only young (`prey_juveniles_only`), the snail only ashore (`prey_ashore_only`), and
        // `prey_weight` makes the bellwing and the capgnawer its main prey.
        // The colony (9, COLONY C1) is on no hunter's list: an anchored body is never prey.
        // The colonist (10, COLONIST-BODY) is on it like any animal: the size window decides
        // (a grown colonist is far outside it), no weight, age or shore rule of its own.
        // RS-SEAMS: the rimling (11) has no body to strike (its fliers are pods, caught at the
        // lure by a later package); the skewgaze (12) is on no list until Wrysk says who eats
        // it (plan §5.3).
        prey: [true, true, false, true, false, true, true, true, false, false, true, false, false],
        strike_power: 0.7,
        prey_max_ratio: 1.5,
        prey_min_body_ratio: 0.0,
        strike_reach_length_fraction: 0.6,
        jaw_band_height_fraction: 0.6,
        vertical_reach_m: 0.0,
        jaw_forward_length_fraction: 0.5,
        strike_warning_scale: 1.0,
        windup_s: 0.15,
        lunge_s: 0.25,
        recovery_s: 3.0,
        strike_cost_s: 100.0,
        lure_power: 1.0,
        // Main prey (bellwing, capgnawer) at 1; the littershredder and an ashore snail at
        // half; a young grazer or seedporter a quarter ("occasionally"). Not-listed lineages
        // carry 1, unread. Order: shredder, grazer, lanternjaw, capgnawer, loftstrider,
        // ripple-snail, bellwing, seedporter, Veilhound, colony, colonist, rimling, skewgaze.
        prey_weight: [0.5, 0.25, 1.0, 1.0, 1.0, 0.5, 1.0, 0.25, 1.0, 1.0, 1.0, 1.0, 1.0],
        prey_juveniles_only: [false, true, false, false, false, false, false, true, false, false, false, false, false],
        prey_ashore_only: [false, false, false, false, false, true, false, false, false, false, false, false, false],
        lunge_blocks: false,
        leaves_own_dead: false,
    };

    /// Whether `prey`'s lineage is on its list.
    pub fn hunts(&self, prey: Founder) -> bool {
        self.prey[prey.index()]
    }

    /// Whole ticks for a phase, never below one.
    pub fn ticks(seconds: f64) -> u32 {
        u32::try_from(cubarium_voxel::ticks_at_least_one(seconds)).unwrap_or(u32::MAX)
    }
}

/// **The minimal gut** (`design/metabolism-meals-2026-10-02.md`, repair 2): a stomach of
/// raw food sized to the current body, digested into the reserve's room only, filled by a
/// body-scaled bite, and an appetite that starts a meal near an empty stomach — sooner the
/// emptier the reserve.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gut {
    /// `k`: the stomach's capacity, raw organic matter per unit of **current** body
    /// (`K = k · body`), so a juvenile has a juvenile's stomach.
    pub stomach_k: f64,
    /// `b`: raw food a bite takes, per unit of current body per second at full effort;
    /// one bite per controller interval. Default `2k / τ` of the lineage's own food, so a
    /// meal fills in about `0.69 τ` with digestion running (repair 2 item 4). Independent
    /// of upkeep.
    pub bite_per_body_s: f64,
    /// `τ` per [`crate::Food`] class, seconds: a class's pool empties at `S / τ` while the
    /// reserve has room for what it yields.
    pub digestion_s: [f64; crate::Food::COUNT],
    /// `s0`, the appetite floor: a fed body (reserve hunger at most 0.5) wants food at
    /// `S ≤ s0 · K`; `s_start` rises linearly to 1 as hunger goes from 0.5 to 1.
    pub s0: f64,
    /// The full event: the eating latch goes off at `S ≥ full_tolerance · K`.
    pub full_tolerance: f64,
    /// **The refill gap** (repair 3 item 3), a fraction of `K`: `s_start` is capped at
    /// `full_tolerance − refill_gap`, so the appetite band never overlaps the full event
    /// and a starving body just declared full waits for its stomach to empty this much
    /// before it wants food again. 0.1.
    #[serde(default = "default_refill_gap")]
    pub refill_gap: f64,
    /// **The gut's mass exponent** `e` (package D1b): throughput scales with body as small
    /// animals' does. The stomach stays `k · body`, but a body of `body` digests in
    /// `τ · (body / body_max)^(1 − e)` and bites `b · (body / body_max)^(e − 1)` per unit
    /// body ([`Gut::throughput_factor`]), so its intake at a full stomach goes as
    /// `body^e` and its intake per unit body falls with size (Kleiber's `e` = 0.75; gut
    /// capacity isometric, retention time growing as `body^0.25`). The adult's numbers are
    /// unchanged; a hatchling digests faster per unit of its body. 1: every size the
    /// adult's per-mass gut.
    #[serde(default = "default_mass_exponent")]
    pub mass_exponent: f64,
}

fn default_refill_gap() -> f64 {
    REFILL_GAP
}

fn default_mass_exponent() -> f64 {
    0.75
}

impl Gut {
    /// The design's gut for a lineage of stomach `k` eating food it digests in `τ`
    /// seconds: `b = 2k / τ`, `τ` for every class, `s0` 0.15, full at 0.98.
    pub fn of(stomach_k: f64, tau_s: f64) -> Gut {
        Gut {
            stomach_k,
            bite_per_body_s: 2.0 * stomach_k / tau_s,
            digestion_s: [tau_s; crate::Food::COUNT],
            s0: APPETITE_FLOOR,
            full_tolerance: FULL_TOLERANCE,
            refill_gap: REFILL_GAP,
            mass_exponent: default_mass_exponent(),
        }
    }

    /// **The throughput factor** of a body of `body` against its lineage's `body_max`:
    /// `(body / body_max)^(e − 1)` ([`Gut::mass_exponent`]), what its digestion rate and
    /// bite per unit body are multiplied by. 1 at `body_max`, for `e` = 1, and for a
    /// degenerate body.
    pub fn throughput_factor(&self, body: f64, body_max: f64) -> f64 {
        if self.mass_exponent == 1.0 || !(body > 0.0) || !(body_max > 0.0) {
            return 1.0;
        }
        (body / body_max).powf(self.mass_exponent - 1.0)
    }

    /// `K`, raw organic matter, for a body of `body`.
    pub fn capacity(&self, body: f64) -> f64 {
        self.stomach_k * body
    }

    /// `s_start` at reserve hunger `hunger`: `s0 + (1 − s0) · max(0, (h − 0.5) / 0.5)`,
    /// capped at `full_tolerance − refill_gap` (repair 3 item 3).
    pub fn s_start(&self, hunger: f64) -> f64 {
        let over = ((hunger - 0.5) / 0.5).clamp(0.0, 1.0);
        (self.s0 + (1.0 - self.s0) * over).min(self.full_tolerance - self.refill_gap)
    }
}

/// **The counter-strike** (§2.7's seam; HUNT-ESCAPE, Wrysk 2026-10-10: grown lanternjaws
/// fight back, "its not like attacking a grazer"): a grown body (at or past its `birth_body`)
/// a strike reaches answers it, wounding the attacker through the hit path ([`crate::Hit`]),
/// `damage × (S_self / S_attacker) × (1 − the attacker's armour)`, the strike's own rule
/// turned round. Whether the strike wounds or kills it is unchanged. A juvenile and a rider
/// do not answer.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Counter {
    /// The answer reaches the attacker's jaw within this of its own footprint, metres.
    pub reach: f64,
    /// Wound per answer at equal size.
    pub damage: f64,
    /// Its cost, in seconds of its own awake upkeep.
    pub cost: f64,
}

impl Counter {
    /// The lanternjaw's answer: its own strike turned on the attacker — power 0.7, the cost of
    /// a strike (100 s of awake upkeep) — and its claws' reach, half a metre. Placeholders.
    pub const LANTERNJAW: Counter = Counter { reach: 0.5, damage: Hunter::LANTERNJAW.strike_power, cost: Hunter::LANTERNJAW.strike_cost_s };
}

fn default_taste_reference_food() -> f64 {
    0.05
}

fn one() -> f64 {
    1.0
}

fn default_scavenge_carrion() -> bool {
    true
}

impl FounderPhysiology {
    /// **A counted lineage** ([`Founding::Pods`], the rimling): it lives as counts and pods,
    /// never as animal bodies.
    pub fn counted(&self) -> bool {
        self.founding == Founding::Pods
    }

    /// **The hunter table behaviour reads**: [`FounderPhysiology::hunter`], except that an
    /// [`opportunist`](FounderPhysiology::opportunist)'s table is there only while its
    /// [`catch_bellwings`](FounderPhysiology::catch_bellwings) switch is on. Every
    /// behavioural and classification read (who hunts whom, who flees whom, the senses'
    /// prey/threat classes, the strike) goes through this; only the config's own
    /// serialisation and reports read the raw field. With the switch off an opportunist
    /// is the plain forager it was before it learned the catch.
    pub fn active_hunter(&self) -> Option<Hunter> {
        self.hunter.filter(|_| !self.opportunist || self.catch_bellwings)
    }

    /// What a unit of each food is worth to this lineage's mouth, 0–1: all 1 unless
    /// [`FounderPhysiology::taste_by_yield`], then each food's yield over the best yield
    /// among the foods it eats ([`FounderPhysiology::eating_diet`]).
    pub fn food_worth(&self) -> [f64; crate::Food::COUNT] {
        let mut worth = [1.0; crate::Food::COUNT];
        if !self.taste_by_yield {
            return worth;
        }
        let best = self.eating_diet().foods().map(|f| self.yield_for(f)).fold(0.0, f64::max);
        if best > 0.0 {
            for f in self.eating_diet().foods() {
                worth[f.index()] = (self.yield_for(f) / best).clamp(0.0, 1.0);
            }
        }
        worth
    }

    /// **How its mouth weighs its foods** (CAPGNAWER-CAPS): by stock, the richest-stock
    /// rule, unless [`FounderPhysiology::taste_by_yield`], then by the worth of the bite
    /// each food gives ([`Weigh::Bite`]).
    pub(crate) fn mouth_weigh(&self) -> Weigh {
        if !self.taste_by_yield {
            return Weigh::Stock;
        }
        let mut half = [0.0; crate::Food::COUNT];
        for f in crate::Food::ALL {
            half[f.index()] = self.bite_half_stock_for(f);
        }
        Weigh::Bite { worth: self.food_worth(), half }
    }

    /// **The lineage whose dead it leaves** (BONDS stage 1, [`Hunter::leaves_own_dead`]):
    /// `own` (this table's lineage) when its hunter table leaves its own dead, else `None`.
    /// Every rule that chooses a dead body for a mouth of this lineage (the mouth's meal, the
    /// carcasses it knows, and through those a kill it remembers) skips
    /// remains of that lineage ([`crate::Remains::left_by`]).
    pub fn dead_left(&self, own: Founder) -> Option<Founder> {
        self.hunter.filter(|h| h.leaves_own_dead).map(|_| own)
    }

    /// **The diet at its mouth**: [`FounderPhysiology::diet`], less carrion when
    /// [`FounderPhysiology::scavenge_carrion`] is off, or for an
    /// [`opportunist`](FounderPhysiology::opportunist) whose catch is switched off
    /// (carrion is the catch's food, on the same rule as [`FounderPhysiology::active_hunter`]).
    pub fn eating_diet(&self) -> crate::Diet {
        if !self.scavenge_carrion || (self.opportunist && !self.catch_bellwings) {
            crate::Diet::of(&self.diet.foods().filter(|&f| f != crate::Food::Carrion).collect::<Vec<_>>())
        } else {
            self.diet
        }
    }

    /// Make this lineage `k` times heavier in org-units: the seven absolute quantities of
    /// its core ([`crate::SpeciesConfig::scale_mass`]) times `k`, and the recorded
    /// [`FounderPhysiology::mass_scale`] with them. Per-unit rates, clocks and metres stay.
    pub fn scale_mass(&mut self, k: f64) {
        self.core.scale_mass(k);
        self.mass_scale *= k;
    }

    /// The frozen phase-one table, one entry per founder.
    ///
    /// The blind littershredder's digestive configuration is set **deliberately, once,
    /// from the real `Taken` composition** of the litter it eats (`voxel-senses-phase1-tests.md`
    /// §2): arena litter is deposited at a 0.02 mineral fraction and
    /// [`take_litter`](cubarium_voxel_flora::Flora::take_litter) returns mineral pro rata
    /// at that fraction with the litter's own retained energy density of 2.0. A tissue
    /// mineral content of 0.02 therefore never binds the mineral budget — the feeder
    /// converts its whole yield share of what it takes — and nothing was
    /// added to the litter and nothing was converted from the carrion or wood pools to
    /// make that so. The bite rate keeps the frondgrazer's placeholder ratio of 0.04
    /// body per second at the founder's smaller body.
    ///
    /// **GUT-MASS** (moved from the presets by MASS-DEFAULT, 2026-10-15): the lineage is
    /// built at [`crate::COMMON_MASS_SCALE`] and then its own [`crate::gut_mass_factor`]
    /// ([`crate::shipped_mass_scale`] in all), with the gut GUT-MASS shipped
    /// ([`gut_mass_gut`]).
    pub fn frozen(founder: Founder) -> FounderPhysiology {
        FounderPhysiology::frozen_for(founder, EcologyClocks::DEFAULT)
    }

    /// [`FounderPhysiology::frozen`] derived for explicit [`EcologyClocks`].
    pub fn frozen_for(founder: Founder, clocks: EcologyClocks) -> FounderPhysiology {
        let mut p = FounderPhysiology::derived(founder, clocks);
        p.scale_mass(crate::COMMON_MASS_SCALE);
        p.scale_mass(crate::gut_mass_factor(founder));
        gut_mass_gut(founder, &mut p);
        p
    }

    /// The placeholder table before the shipped mass scale: every absolute quantity at
    /// the value its comment derives, `mass_scale` 1, and the gut before GUT-MASS.
    /// [`FounderPhysiology::frozen`] is this x [`crate::shipped_mass_scale`].
    pub fn placeholder(founder: Founder) -> FounderPhysiology {
        FounderPhysiology::derived(founder, EcologyClocks::DEFAULT)
    }

    /// Derive the unscaled placeholder table for `founder` from `clocks`.
    pub fn derived(founder: Founder, clocks: EcologyClocks) -> FounderPhysiology {
        let mut p = FounderPhysiology::placeholder_table_for(founder, clocks);
        p.burr_coat = burr_coat_of(founder);
        p.senses = senses_of(founder);
        p.vigilance = crate::vigil::vigilance_of(founder);
        p.sprint = crate::gait::sprint_of(founder);
        p.hunker = crate::vigil::hunker_of(founder);
        p.herding = crate::herding::herding_of(founder);
        p.bowel = crate::bowel::bowel_of(founder);
        p.nursing = crate::nurse::nursing_derived(founder, clocks, p.core.maintenance_per_s);
        p.grooming = crate::groom::grooming_of(founder);
        p.intent = crate::intent::intent_of(founder);
        p.calls = crate::calls::calls_of(founder);
        p.rest = crate::sleep::rest_of(founder);
        p.defence = crate::defend::defence_of(founder);
        p.young = crate::roam::young_of(founder);
        p.kick = crate::kick::kick_of(founder);
        p.drop = crate::step::jump::drop_of(founder);
        p.wade = crate::step::jump::wade_of(founder);
        p.rhythm = crate::rhythm::rhythm_of(founder);
        p.cadence = crate::rhythm::cadence_of(founder);
        p.arrival_group = arrival_group_of(founder);
        p.arrival_effort = arrival_effort_of(founder);
        p.pigment = crate::pigment::uptake_derived(founder, clocks);
        p.water_need_m3_per_day = crate::wild_thirst::need_derived(founder, clocks);
        p
    }

    fn placeholder_table_for(founder: Founder, clocks: EcologyClocks) -> FounderPhysiology {
        use crate::derive;
        match founder {
            Founder::Blind => {
                let spec = derive::animal_spec(Founder::Blind).expect("Blind has an AnimalSpec");
                let maint = derive::maintenance_per_s(spec, clocks);
                FounderPhysiology {
                core: SpeciesConfig {
                    maintenance_per_s: maint,
                    // ECO-C1 (1 org = 1 kg dry): 0.2 g dry half-saturation for litter/caps/film.
                    bite_half_stock: 0.0002,
                    // ECO-C3 (Stage B P4): 3.5% tissue N across body lineages.
                    n_tissue: 0.035,
                    body_max: 0.0125,
                    growth_max_per_s: derive::growth_max_per_s(0.0125, 0.07 * 0.0125, spec, clocks),
                    growth_reserve_floor: SMALL_YOUNG_GROWTH_RESERVE_FLOOR,
                    body_min: 0.07 * 0.0125,
                    birth_body: 0.40 * 0.0125,
                    birth_cost: 1.8 * 0.07 * 0.0125,
                    reserve_cap: 0.30,
                    fuel_cap: 0.15,
                    n_pool_half_life_s: crate::default_n_pool_half_life_s(),
                    n_pool_cap: crate::default_n_pool_cap(),
                    drown_depth_m: 0.2,
                    energy_density: 2.0,
                    reproduction: Reproduction {
                        egg_organic: 1.2 * 0.07 * 0.0125,
                        surplus_floor: 0.25 * 1.2 * 0.07 * 0.0125,
                        clutch_max: 3,
                        brood_share: 0.8,
                        birth_interval_s: 0.08 * clocks.bio_year_s,
                        incubation_s: 0.01 * clocks.bio_year_s,
                        surplus_hold_s: 0.015 * clocks.bio_year_s,
                        clutch_hold_max_s: 0.25 * clocks.day_s,
                        ..Reproduction::EGGS_PLACEHOLDER
                    },
                    lifespan_median_s: derive::lifespan_median_s(spec, clocks),
                },
                fruit_bite_half_stock: None,
                larva: None,
                nest: None,
                larva_bite_half_stock: None,
                larva_sight_m: 0.0,
                give_up_fraction: None,
                // CARE-COSTS (ECO-C3): +30% of awake upkeep at full healing speed.
                heal_cost: Some(derive::heal_cost_for(spec, clocks)),
                give_up_vs_memory: 0.0,
                foliage_handling: 1.0,
                strip_exponent: 0.0,
                // Full cruise at its basal rate (1.0x upkeep).
                motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                cruise_body_lengths_per_s: 1.0,
                yaw_cap_rad_per_s: 2.0,
                // Two thirds of its length both ways; everything taller is a wall.
                step_up_m: 0.25,
                step_down_m: 0.25,
                climbs_walls: true,
                wall_climb_cost_factor: WALL_CLIMB_COST_FACTOR,
                climb_speed_fraction: 0.5,
                wade_height_fraction: 0.25,
                drown_height_fraction: 1.0,
                drown_after_s: DROWN_AFTER_S,
                // The ladder's littershredder (package L,
                // `design/handoffs/voxel-ladder-growth-2026-09-23.md` §3): 0.375 m long,
                // a third of that in section — 3 x 1 x 1 cells of 0.125 m.
                adult_length_m: 0.375,
                adult_width_m: 0.125,
                adult_height_m: 0.125,
                eye_height_fraction: EYE_HEIGHT_FRACTION,
                mouth_ceiling_fraction: MOUTH_CEILING_FRACTION,
                mouth_floor_fraction: 0.0,
                bite_spill_fraction: 0.0,
                contact_height_fraction: CONTACT_HEIGHT_FRACTION,
                mouth_reach_length_fraction: MOUTH_REACH_LENGTH_FRACTION,
                // ECO-REBALANCE working default 2026-12-11: real litter eaters retain about
                // 15–30% of intake. With both lean yields, the 512 world had 138 shredders
                // at day 40, down from about 460 (/build/scratch/ECO-REBALANCE/arms/out-f-lean2).
                // MEAT-VH (web-solve-c, Wrysk 2026-11-03): carrion at MEAT_YIELD.
                yield_by_food: [
                    0.25,
                    CAP_FILM_YIELD,
                    MEAT_YIELD,
                    FOLIAGE_YIELD,
                    CAP_FILM_YIELD,
                    NECTAR_YIELD,
                    FRUIT_YIELD,
                    LARVA_YIELD,
                ],
                protein_digestibility: PROTEIN_DIGESTIBILITY,
                organ_structure_fraction: 0.05,
                active: crate::Activity::Leaning,
                active_window: crate::ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 },
                lure_daylight: false,
                flower_ambush_m: 1.0,
                catch_bellwings: false,
                scavenge_carrion: true,
                pollen_by_contact: false,
                taste_by_yield: false,
                opportunist: false,
                catch_ceiling_m: 0.4,
                catch_gain_min: 0.0,
                catch_foray_m: 0.0,
                catch_foray_min: 2.0,
                catch_foray_s: 8.0,
                sleep_upkeep: derive::sleep_upkeep(spec.endotherm, clocks),
                wake_hunger: WAKE_HUNGER,
                emergency_clear_hunger: EMERGENCY_CLEAR_HUNGER,
                // Litter: k 0.02, τ 120 s.
                gut: Gut::of(0.02, 120.0),
                hunter: None,
                armour: 0.0,
                agility: 0.3,
                counter: None,
                adult_size_window_factor: 1.0,
                mass_scale: 1.0,
                taste_reference_food: default_taste_reference_food(),
                taste_reference: None,
                // Litter and carrion (Wrysk, 2026-10-01: the shredder goes back to litter;
                // the capgnawer owns the glowcap caps, roster R1). Its cap-tissue yield
                // stays as the capgnawer's template.
                diet: crate::Diet::of(&[crate::Food::Litter, crate::Food::Carrion]),
                founding: Founding::Bodies,
                founding_site: FoundingSite::LitterBed,
                founding_count: 8,
                founding_together: false,
                founding_min_region_faces: 0,
                founding_per_world: false,
                arrival_group: 0,
                arrival_effort: DEFAULT_ARRIVAL_EFFORT,
                aquatic: false,
                water_margin_m: 0.0,
                amphibious: None,
                egg_site: EggSite::Litter,
                flight: None,
                glider: None,
                gut_seeds: None,
                burr_coat: 0.0,
                senses: SenseTable::default(),
                vigilance: crate::Vigilance::default(),
                sprint: crate::Sprint::default(),
                hunker: crate::Hunker::default(),
                herding: crate::Herding::default(),
                bowel: crate::Bowel::default(),
                nursing: crate::Nursing::default(),
                grooming: crate::Grooming::default(),
                intent: crate::IntentKnobs::default(),
                brain: crate::BrainArbitration::default(),
                kick: None,
                defence: crate::Defence::default(),
                young: crate::roam::Young::default(),
                calls: crate::calls::CallTable::default(),
                rest: crate::sleep::RestTable::default(),
                dispersal: crate::Dispersal::default(),
                drop: crate::DropRule::default(),
                wade: crate::WadeRule::default(),
                rhythm: crate::Rhythm::default(),
                cadence: crate::Cadence::default(),
                pack: None,
                social: None,
                temperament: crate::TemperamentTable::default(),
                pigment: crate::pigment::PigmentUptake::default(),
                water_need_m3_per_day: 0.0,
                drink_days_per_s: default_drink_days_per_s(),
            }
            }
            Founder::Browser => {
                let spec = derive::animal_spec(Founder::Browser).expect("Browser has an AnimalSpec");
                FounderPhysiology {
                fruit_bite_half_stock: None,
                larva: None,
                nest: None,
                larva_bite_half_stock: None,
                larva_sight_m: 0.0,
                give_up_fraction: None,
                heal_cost: None,
                give_up_vs_memory: 0.0,
                foliage_handling: 1.0,
                strip_exponent: 0.0,
                // The browser founder *is* the frondgrazer: the landed round-4 numbers
                // stand, including their deliberately mineral-hungry tissue against
                // foliage. Only the cost settings are new.
                core: SpeciesConfig {
                    maintenance_per_s: derive::maintenance_per_s(spec, clocks),
                    growth_max_per_s: derive::growth_max_per_s(0.05, 0.005, spec, clocks),
                    lifespan_median_s: derive::lifespan_median_s(spec, clocks),
                    reproduction: Reproduction {
                        surplus_floor: 0.10 * 0.25 * 0.05,
                        gestation_s: 0.30 * clocks.bio_year_s,
                        birth_interval_s: 0.20 * clocks.bio_year_s,
                        surplus_hold_s: 0.02 * clocks.bio_year_s,
                        ..Reproduction::LIVE_BIRTH_PLACEHOLDER
                    },
                    ..SpeciesConfig::frondgrazer()
                },
                // ECO-C3 (Stage B P4): endotherm cruise motor cost 0.8x awake upkeep.
                motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                cruise_body_lengths_per_s: 1.0,
                yaw_cap_rad_per_s: 2.0,
                // Its own height both ways; a longer drop waits for the retrain (see the
                // field).
                step_up_m: 0.375,
                step_down_m: 0.375,
                climbs_walls: false,
                wall_climb_cost_factor: WALL_CLIMB_COST_FACTOR,
                climb_speed_fraction: 0.5,
                wade_height_fraction: 0.5,
                drown_height_fraction: 1.0,
                drown_after_s: DROWN_AFTER_S,
                // The ladder's frondgrazer (package L, same brief §3): 0.75 x 0.375 x
                // 0.375 m, 6 x 3 x 3 cells of 0.125 m.
                adult_length_m: 0.75,
                adult_width_m: 0.375,
                adult_height_m: 0.375,
                eye_height_fraction: EYE_HEIGHT_FRACTION,
                mouth_ceiling_fraction: MOUTH_CEILING_FRACTION,
                mouth_floor_fraction: 0.0,
                bite_spill_fraction: 0.0,
                contact_height_fraction: CONTACT_HEIGHT_FRACTION,
                mouth_reach_length_fraction: MOUTH_REACH_LENGTH_FRACTION,
                // The browser eats foliage and nothing else; the other three are the
                // same number so that a class it cannot reach is never a silent zero.
                yield_by_food: [FOLIAGE_YIELD; crate::Food::COUNT],
                protein_digestibility: PROTEIN_DIGESTIBILITY,
                organ_structure_fraction: 0.10,
                active: crate::Activity::Leaning,
                active_window: crate::ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 },
                lure_daylight: false,
                flower_ambush_m: 1.0,
                catch_bellwings: false,
                scavenge_carrion: true,
                pollen_by_contact: false,
                taste_by_yield: false,
                opportunist: false,
                catch_ceiling_m: 0.4,
                catch_gain_min: 0.0,
                catch_foray_m: 0.0,
                catch_foray_min: 2.0,
                catch_foray_s: 8.0,
                sleep_upkeep: derive::sleep_upkeep(spec.endotherm, clocks),
                wake_hunger: WAKE_HUNGER,
                emergency_clear_hunger: EMERGENCY_CLEAR_HUNGER,
                // Foliage: k 0.06, τ 120 s.
                gut: Gut::of(0.06, 120.0),
                hunter: None,
                // The saddle shield (§2.7).
                armour: 0.25,
                agility: 0.5,
                counter: None,
                adult_size_window_factor: 1.0,
                mass_scale: 1.0,
                taste_reference_food: default_taste_reference_food(),
                taste_reference: None,
                diet: crate::Diet::only(crate::Food::Foliage),
                founding: Founding::Bodies,
                founding_site: FoundingSite::AtFood,
                founding_count: 8,
                founding_together: false,
                founding_min_region_faces: 0,
                founding_per_world: false,
                arrival_group: 0,
                arrival_effort: DEFAULT_ARRIVAL_EFFORT,
                aquatic: false,
                water_margin_m: 0.0,
                amphibious: None,
                egg_site: EggSite::Litter,
                flight: None,
                glider: None,
                gut_seeds: None,
                burr_coat: 0.0,
                senses: SenseTable::default(),
                vigilance: crate::Vigilance::default(),
                sprint: crate::Sprint::default(),
                hunker: crate::Hunker::default(),
                herding: crate::Herding::default(),
                bowel: crate::Bowel::default(),
                nursing: crate::Nursing::default(),
                grooming: crate::Grooming::default(),
                intent: crate::IntentKnobs::default(),
                brain: crate::BrainArbitration::default(),
                kick: None,
                defence: crate::Defence::default(),
                young: crate::roam::Young::default(),
                calls: crate::calls::CallTable::default(),
                rest: crate::sleep::RestTable::default(),
                dispersal: crate::Dispersal::default(),
                drop: crate::DropRule::default(),
                wade: crate::WadeRule::default(),
                rhythm: crate::Rhythm::default(),
                cadence: crate::Cadence::default(),
                pack: None,
                social: None,
                temperament: crate::TemperamentTable::default(),
                pigment: crate::pigment::PigmentUptake::default(),
                water_need_m3_per_day: 0.0,
                drink_days_per_s: default_drink_days_per_s(),
            }
            }
            // The lanternjaw (`design/predation-and-flight-2026-09-28.md` §2.12): a slim
            // scorpid ambusher, 1.0 × 0.25 × 0.45 m, its daily need two thirds of the grazer's (the minimal gut).
            // Numbers the note pins are its own; the others are stated where they sit.
            Founder::Lanternjaw => {
                let spec = derive::animal_spec(Founder::Lanternjaw).expect("Lanternjaw has an AnimalSpec");
                FounderPhysiology {
                fruit_bite_half_stock: None,
                larva: None,
                nest: None,
                larva_bite_half_stock: None,
                larva_sight_m: 0.0,
                give_up_fraction: None,
                heal_cost: None,
                give_up_vs_memory: 0.0,
                foliage_handling: 1.0,
                strip_exponent: 0.0,
                core: SpeciesConfig {
                    maintenance_per_s: derive::maintenance_per_s(spec, clocks),
                    // The browser's K scaled by body (0.005 × 0.035 / 0.05).
                    bite_half_stock: 0.0007,
                    n_tissue: 0.035,
                    body_max: 0.035,
                    growth_max_per_s: derive::growth_max_per_s(0.035, 0.0014, spec, clocks),
                    growth_reserve_floor: SMALL_YOUNG_GROWTH_RESERVE_FLOOR,
                    body_min: 0.0014,
                    birth_body: 0.01225,
                    birth_cost: 1.8 * 0.0014,
                    reserve_cap: 0.35,
                    fuel_cap: 0.15,
                    n_pool_half_life_s: crate::default_n_pool_half_life_s(),
                    n_pool_cap: crate::default_n_pool_cap(),
                    drown_depth_m: 0.2,
                    energy_density: 2.0,
                    reproduction: Reproduction {
                        egg_organic: 1.2 * 0.0014,
                        surplus_floor: 0.25 * 1.2 * 0.0014,
                        clutch_max: 6,
                        birth_interval_s: 0.35 * clocks.bio_year_s,
                        surplus_hold_s: 0.015 * clocks.bio_year_s,
                        clutch_hold_max_s: 0.25 * clocks.day_s,
                        brood_share: LANTERNJAW_BROOD_SHARE,
                        ..Reproduction::DORMANT_EGGS_PLACEHOLDER
                    },
                    lifespan_median_s: derive::lifespan_median_s(spec, clocks),
                },
                // Full cruise at its basal rate (1.0x upkeep).
                motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                cruise_body_lengths_per_s: 0.6,
                yaw_cap_rad_per_s: 2.0,
                // Its own height both ways, the browser's rule.
                step_up_m: 0.45,
                step_down_m: 0.45,
                climbs_walls: false,
                wall_climb_cost_factor: WALL_CLIMB_COST_FACTOR,
                climb_speed_fraction: 0.5,
                wade_height_fraction: 0.5,
                drown_height_fraction: 1.0,
                drown_after_s: DROWN_AFTER_S,
                adult_length_m: 1.0,
                adult_width_m: 0.25,
                adult_height_m: 0.45,
                eye_height_fraction: EYE_HEIGHT_FRACTION,
                mouth_ceiling_fraction: MOUTH_CEILING_FRACTION,
                mouth_floor_fraction: 0.0,
                bite_spill_fraction: 0.0,
                contact_height_fraction: CONTACT_HEIGHT_FRACTION,
                mouth_reach_length_fraction: MOUTH_REACH_LENGTH_FRACTION,
                // Carrion is the one food its mouth takes; every class carries the same
                // number so none is a silent zero. LJ-GROW: a predatory insect's
                // conversion ([`LANTERNJAW_YIELD`]), not the litter feeders' 0.5.
                // MEAT-VH (web-solve-c, Wrysk 2026-11-03): carrion at MEAT_YIELD.
                yield_by_food: {
                    let mut y = [LANTERNJAW_YIELD; crate::Food::COUNT];
                    y[crate::Food::Carrion.index()] = MEAT_YIELD;
                    y
                },
                protein_digestibility: PROTEIN_DIGESTIBILITY,
                organ_structure_fraction: 0.10,
                // S3 (D1, Wrysk 2026-10-06): active wherever it is dark — at night, and by
                // day in caves and deep shade with the daylight-mimic switch off.
                // MIMIC turns that switch on for flower-side daytime ambushes.
                active: crate::Activity::DarkActive,
                active_window: crate::ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 },
                lure_daylight: true,
                flower_ambush_m: 1.0,
                catch_bellwings: false,
                scavenge_carrion: true,
                pollen_by_contact: false,
                taste_by_yield: false,
                opportunist: false,
                catch_ceiling_m: 0.4,
                catch_gain_min: 0.0,
                catch_foray_m: 0.0,
                catch_foray_min: 2.0,
                catch_foray_s: 8.0,
                sleep_upkeep: derive::sleep_upkeep(spec.endotherm, clocks),
                wake_hunger: WAKE_HUNGER,
                emergency_clear_hunger: EMERGENCY_CLEAR_HUNGER,
                // Meat: k 0.15, τ 300 s (an ambusher's rare large meal).
                gut: Gut::of(0.15, 300.0),
                hunter: Some(Hunter::LANTERNJAW),
                armour: 0.0,
                agility: 0.0,
                // HUNT-ESCAPE (Wrysk 2026-10-10): a grown lanternjaw fights back.
                counter: Some(Counter::LANTERNJAW),
                // LANTERNJAW-LIFE: a grown lanternjaw counts as twelve times its body in a
                // hunter's window. A lone Veilhound's window (1.5 × its 2.74) is 4.1, under
                // a new adult's 12 × 0.3675 = 4.4, so a hound takes one only with packmates
                // beside it (two at a new adult, four at a full-grown one); no seedporter
                // (window 1.0 × 0.356) ever takes one. Juveniles count at their own size.
                adult_size_window_factor: 12.0,
                mass_scale: 1.0,
                taste_reference_food: default_taste_reference_food(),
                taste_reference: None,
                diet: crate::Diet::only(crate::Food::Carrion),
                // §2.9: a fresh world is founded with a buried egg bank, not adults.
                founding: Founding::Clutches,
                founding_site: FoundingSite::AtFood,
                founding_count: 3,
                founding_together: false,
                founding_min_region_faces: 0,
                founding_per_world: false,
                arrival_group: 0,
                arrival_effort: DEFAULT_ARRIVAL_EFFORT,
                aquatic: false,
                water_margin_m: 0.0,
                amphibious: None,
                egg_site: EggSite::Litter,
                flight: None,
                glider: None,
                gut_seeds: None,
                burr_coat: 0.0,
                senses: SenseTable::default(),
                vigilance: crate::Vigilance::default(),
                sprint: crate::Sprint::default(),
                hunker: crate::Hunker::default(),
                herding: crate::Herding::default(),
                bowel: crate::Bowel::default(),
                nursing: crate::Nursing::default(),
                grooming: crate::Grooming::default(),
                intent: crate::IntentKnobs::default(),
                brain: crate::BrainArbitration::default(),
                kick: None,
                defence: crate::Defence::default(),
                young: crate::roam::Young::default(),
                calls: crate::calls::CallTable::default(),
                rest: crate::sleep::RestTable::default(),
                dispersal: crate::Dispersal::default(),
                drop: crate::DropRule::default(),
                wade: crate::WadeRule::default(),
                rhythm: crate::Rhythm::default(),
                cadence: crate::Cadence::default(),
                pack: None,
                social: None,
                temperament: crate::TemperamentTable::default(),
                pigment: crate::pigment::PigmentUptake::default(),
                water_need_m3_per_day: 0.0,
                drink_days_per_s: default_drink_days_per_s(),
            }
            }
            // The capgnawer (roster R1, `design/handoffs/voxel-roster-2026-10-01.md`): the
            // glowcap's grazer, built from the littershredder by **body volume**, the way
            // P1 built the lanternjaw from the grazer (predation §2.12).
            //
            // Volume ratio: its adult body 0.25 × 0.21 × 0.19 m = 0.009975 m³ over the
            // shredder's 0.375 × 0.125 × 0.125 m = 0.005859 m³, **r = 1.7024**
            // ([`CAPGNAWER_VOLUME_RATIO`]). Every stock (body_max, body_min, birth_body,
            // the clutch: egg_organic and surplus_floor) and the absolute growth rate
            // (growth_max_per_s) is the shredder's × r
            // ([`SpeciesConfig::scale_mass`], which scales exactly those). Upkeep and the
            // motor are already per unit of body per second, so they stay and the absolute
            // upkeep scales with the body: specific rates equal the shredder's. The reserve
            // cap is a fraction of body, so the reserve ceiling `reserve_cap · body_max`
            // also scales by r (multiplying the fraction too would scale it by r²). Clocks
            // (hold, interval, incubation, lifespan) are the shredder's: its reproduction
            // mode and timings.
            Founder::Capgnawer => {
                let shredder = FounderPhysiology::derived(Founder::Blind, clocks);
                let spec = derive::animal_spec(Founder::Capgnawer).expect("Capgnawer has an AnimalSpec");
                let mut core = shredder.core;
                core.scale_mass(CAPGNAWER_VOLUME_RATIO);
                core.maintenance_per_s = derive::maintenance_per_s(spec, clocks);
                core.growth_reserve_floor = SMALL_YOUNG_GROWTH_RESERVE_FLOOR;
                // Its eggs go at the fungus (the capgnawer package, 2026-10-05): within
                // half a metre of a glowcap holding caps, so the young hatch at their food.
                core.reproduction.egg_fungus_radius_m = CAPGNAWER_EGG_FUNGUS_RADIUS_M;
                FounderPhysiology {
                    core,
                    // A gripping six-legged walker on bark: it keeps the shredder's legs
                    // (0.25 m both ways, climbs walls, wades a quarter of its height).
                    adult_length_m: 0.25,
                    adult_width_m: 0.21,
                    adult_height_m: 0.19,
                    // ECO-REBALANCE working default 2026-12-11: real fungus eaters retain about
                    // 15–30% of intake. With both lean yields, the 512 world had 144 gnawers at
                    // day 40, down from about 2,600 (/build/scratch/ECO-REBALANCE/arms/out-f-lean2).
                    yield_by_food: [
                        0.5 * LITTER_YIELD,
                        0.17,
                        MEAT_YIELD,
                        FOLIAGE_YIELD,
                        CAP_FILM_YIELD,
                        NECTAR_YIELD,
                        FRUIT_YIELD,
                        LARVA_YIELD,
                    ],
                    diet: crate::Diet::of(&[crate::Food::CapTissue, crate::Food::Litter]),
                    // ROLES5 (role call 5A): caps are worth their yield, litter its own weak
                    // one, so litter tastes weak and the fungal scent leads it to the caps.
                    taste_by_yield: true,
                    // Caps: k 0.02, τ 120 s; the shredder's daily need (its own row). The young's
                    // gut runs faster per unit of body (YOUNG-GROWTH-2).
                    gut: Gut { mass_exponent: SMALL_YOUNG_GUT_MASS_EXPONENT, ..Gut::of(0.02, 120.0) },
                    // Near glowcap stands: a face from which its mouth reaches a stocked cap
                    // (the diet-driven food filter).
                    founding: Founding::Bodies,
                    founding_site: FoundingSite::AtFood,
                    founding_count: 0,
                    egg_site: EggSite::Fungus,
                    motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                    ..shredder
                }
            }
            // The loftstrider (roster R1; `design/organism-large-animals-2026-09-23.md` §3):
            // the tall browser, built from the frondgrazer by **body volume**.
            //
            // Volume ratio, from its **hull** (1.5 × 0.55 × 0.45 m = 0.37125 m³, the body
            // that carries the tissue; the 2.2 × 2.2 × 3.4 m leg and frond envelope is its
            // geometry, not its mass) over the grazer's 0.75 × 0.375 × 0.375 m =
            // 0.10547 m³: **r = 3.52** ([`LOFTSTRIDER_VOLUME_RATIO`]). Stocks and absolute
            // rates are the grazer's × r ([`SpeciesConfig::scale_mass`]); upkeep and the
            // motor are per unit of body, so specific rates equal the grazer's; the reserve
            // ceiling scales with the body. Long-lived and slow: one young per birth (a
            // gestation), the gestation 3× the grazer's and the median lifespan 3× the
            // grazer's. Young follow their sensed family through `crate::roam` and `crate::herding`.
            Founder::Loftstrider => {
                let grazer = FounderPhysiology::derived(Founder::Browser, clocks);
                let spec = derive::animal_spec(Founder::Loftstrider).expect("Loftstrider has an AnimalSpec");
                let mut core = grazer.core;
                core.scale_mass(LOFTSTRIDER_VOLUME_RATIO);
                core.reserve_cap = 0.30;
                core.fuel_cap = 0.10;
                core.lifespan_median_s = derive::lifespan_median_s(spec, clocks);
                core.growth_max_per_s = derive::growth_max_per_s(core.body_max, core.body_min, spec, clocks);
                core.reproduction.surplus_floor = 0.10 * core.reserve_cap * core.body_max;
                core.reproduction.gestation_s = 0.45 * clocks.bio_year_s;
                core.reproduction.surplus_hold_s = 0.02 * clocks.bio_year_s;
                core.reproduction.birth_interval_s = 0.25 * clocks.bio_year_s;
                core.reproduction.litters_per_year = 1;
                core.reproduction.breeding_phase = 0.80;
                core.reproduction.breeding_window = 0.15;
                core.maintenance_per_s = derive::maintenance_per_s(spec, clocks);
                FounderPhysiology {
                    core,
                    // Long legs: a step of a third of its 3.4 m height both ways (Wrysk
                    // 2026-10-02: "on the order of like 1/3 of its height based on its leg
                    // anatomy, so 1+ m"); 1.0 m on a 0.25 m voxel. No wall climbing.
                    step_up_m: 1.15,
                    step_down_m: 1.15,
                    climbs_walls: false,
                    // It wades to a quarter of its height (0.85 m adult, under the hull)
                    // where the grazer drowns at 0.375 m, and is under at the eye ring.
                    wade_height_fraction: 0.25,
                    drown_height_fraction: 0.44,
                    adult_length_m: 2.2,
                    adult_width_m: 2.2,
                    adult_height_m: 3.4,
                    // The eye ring at 1.5 m of 3.4.
                    eye_height_fraction: 0.44,
                    // The mouth band 0.8–3.5 m of 3.4: fronds from shrub height to the
                    // crowns, never turf, rosettes or ground cover.
                    mouth_floor_fraction: 0.235,
                    mouth_ceiling_fraction: 1.03,
                    // The sloppy feeder: a quarter of each bite falls to the litter at
                    // its face.
                    bite_spill_fraction: 0.25,
                    // Its feet meet the terrain, not its hull: contact at the knee, 0.5 m.
                    contact_height_fraction: 0.15,
                    // On no prey list until the chorister (R3); no defence counter.
                    armour: 0.0,
                    agility: 0.0,
                    counter: None,
                    diet: crate::Diet::only(crate::Food::Foliage),
                    // Near the tallest stands: a face from which its banded mouth reaches
                    // a stocked layer.
                    founding: Founding::Bodies,
                    founding_site: FoundingSite::AtFood,
                    founding_count: 0,
                    founding_per_world: true,
                    arrival_group: 0,
                    arrival_effort: DEFAULT_ARRIVAL_EFFORT,
                    // LS-TOGETHER, Wrysk 2026-10-11: "those loftstriders can never meet
                    // each other to breed". Found one family on a shared home range.
                    founding_together: true,
                    founding_min_region_faces: 500,
                    motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                    // Foliage: k 0.06 (Stage B P4).
                    gut: Gut::of(0.06, 120.0),
                    // LS-ROAM (Wrysk 2026-10-14: "they need to graze and move on"): it leaves a
                    // stand once its offer falls to its own average intake while foraging,
                    // the marginal value theorem's rule; its stands offered twice the filling
                    // rate, so the gut-only threshold never moved it.
                    give_up_vs_memory: 1.0,
                    // CARE-COSTS (ECO-C3): +30% of awake upkeep at full healing speed.
                    heal_cost: Some(derive::heal_cost_for(spec, clocks)),
                    ..grazer
                }
            }
            // The ripple-snail (roster R2b, `design/handoffs/voxel-roster-2026-10-01.md`):
            // a slow, water-bound grazer of glassfilm, built from the littershredder by
            // **body volume** exactly as the capgnawer is. Its adult body 0.19 × 0.19 ×
            // 0.063 m = 0.002274 m³ over the shredder's 0.005859 m³: **r = 0.388**
            // ([`RIPPLE_SNAIL_VOLUME_RATIO`]). Stocks and absolute rates scale by r
            // ([`SpeciesConfig::scale_mass`]); upkeep and the motor are per unit of body,
            // so specific rates equal the shredder's. The shredder's eggs, timings,
            // lifespan and legs.
            // The bellwing (F1, predation-and-flight §3.3, §3.9): a bell body 0.125 m long
            // and wide, 0.0625 m tall, on a 0.375 m span; `body_max` 0.001 (x1), pinned by
            // the note. Built from the littershredder **by mass** (k = 0.001 / 0.0125 =
            // 0.08, [`SpeciesConfig::scale_mass`]) as the capgnawer is by volume: a small
            // invertebrate-sized animal, so the shredder's per-unit upkeep, its eggs
            // (on the litter of the face below its perch), timings and lifespan. Upkeep
            // and the motor are per unit of body, so specific rates equal the shredder's.
            Founder::Bellwing => {
                let shredder = FounderPhysiology::derived(Founder::Blind, clocks);
                let spec = derive::animal_spec(Founder::Bellwing).expect("Bellwing has an AnimalSpec");
                let mut core = shredder.core;
                core.scale_mass(BELLWING_MASS_RATIO);
                core.lifespan_median_s = derive::lifespan_median_s(spec, clocks);
                core.maintenance_per_s = derive::maintenance_per_s(spec, clocks);
                // ECO-C1 (1 org = 1 kg dry): a tenth of a bloomcrown/vine flower's nectar (~2e-4 kg).
                core.bite_half_stock = 2.0e-5;
                core.body_min = 0.1 * core.body_max;
                core.birth_body = 0.5 * core.body_max;
                core.growth_max_per_s = derive::growth_max_per_s(core.body_max, core.body_min, spec, clocks);
                core.reserve_cap = 0.30;
                core.fuel_cap = 0.15;
                core.reproduction.egg_organic = 0.01 * core.body_max;
                core.reproduction.surplus_floor = 0.25 * core.reproduction.egg_organic;
                core.reproduction.clutch_max = 5;
                core.reproduction.brood_share = 0.0;
                core.n_tissue = 0.035;
                core.reproduction.birth_interval_s = 0.04 * clocks.bio_year_s;
                core.reproduction.clutch_hold_max_s = 0.25 * clocks.day_s;
                core.reproduction.surplus_hold_s = 0.015 * clocks.bio_year_s;
                // BELLWING-LIFE: it breeds only through its nest ([`crate::nesting`]).
                core.reproduction.breeds = false;
                FounderPhysiology {
                    core,
                    // BELLWING-LIFE (Wrysk 2026-12-03, 2026-12-07): a hummingbird's life on a
                    // held flower patch ([`crate::nesting`]), not an insect's: no eggs on
                    // hosts, no crown larvae. Its animal rule does not breed (`breeds` off
                    // below); the nesting step lays, feeds and fledges.
                    egg_site: EggSite::Vine,
                    larva: None,
                    nest: Some(crate::nesting::Nesting::derived(clocks)),
                    // Cruise 8 BL/s, 1 m/s at 0.125 m (§3.3).
                    cruise_body_lengths_per_s: 8.0,
                    adult_length_m: 0.125,
                    adult_width_m: 0.125,
                    adult_height_m: 0.0625,
                    // It never walks: no step, no wall climb. Wades and drowns at its
                    // height (unread aloft: a flyer never enters water).
                    step_up_m: 0.0,
                    step_down_m: 0.0,
                    climbs_walls: false,
                    // Nectar at [`NECTAR_YIELD`]; every other class carries the foliage
                    // yield so none is a silent zero.
                    yield_by_food: {
                        let mut y = [FOLIAGE_YIELD; crate::Food::COUNT];
                        y[crate::Food::Nectar.index()] = NECTAR_YIELD;
                        y
                    },
                    protein_digestibility: PROTEIN_DIGESTIBILITY,
                    organ_structure_fraction: 0.10,
                    active: crate::Activity::Leaning,
                    // LURE (Wrysk 2026-10-06: "dusk/dawn is fine for them to fly as well as
                    // day"): a twilight flyer, awake from an hour before sunrise to an hour
                    // after sunset, asleep only in deep night. Many moths and other insects
                    // fly in a dusk peak and a smaller dawn one (Lewis & Taylor 1965); the
                    // crepuscular hawkmoths feed at flowers at dusk (Herrera 1992; Kelber,
                    // Balkenius & Warrant 2002), and the twilight bee Megalopta forages in
                    // about the hour after sunset and before sunrise (Warrant et al. 2004).
                    active_window: crate::ActiveWindow { before_rise_h: 1.0, after_set_h: 1.0 },
                    agility: 0.0,
                    diet: crate::Diet::only(crate::Food::Nectar),
                    founding: Founding::Bodies,
                    founding_site: FoundingSite::NearNectar,
                    founding_count: 0,
                    flight: Some(Flight::BELLWING),
                    // ECO-C1 (1 org = 1 kg dry): taste reads nectar against a full flower (~2e-4 kg dry).
                    taste_reference: Some(2.0e-4),
                    // Heterothermic moth (ECO-C3 Stage B P4): ectotherm perched sleep, 3.0x flight motor.
                    sleep_upkeep: derive::sleep_upkeep(spec.endotherm, clocks),
                    motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                    // Nectar: k 0.03, τ 30 s (many small sips).
                    gut: Gut::of(0.03, 30.0),
                    // CARE-COSTS: the shared heal cost (+16 % of its 2.08e-5 upkeep), not the
                    // littershredder's.
                    heal_cost: None,
                    ..shredder
                }
            }
            // The seedporter (F3, Brief F3; predation-and-flight §3.5, §3.9): the frondgrazer's
            // table by **body volume**, as R1 built the loftstrider: 0.5 × 0.25 × 0.2 m over
            // the grazer's 0.75 × 0.375 × 0.375 m, r ≈ 0.237 ([`SEEDPORTER_VOLUME_RATIO`]),
            // so `body_max` 0.05 × r ≈ 0.012 (§3.9). Upkeep and the motor are per unit of
            // body, so its specific rates are the grazer's. It walks at 1 BL/s, climbs stems
            // and vine faces at half that for the shredder's climbing cost, glides
            // ([`Glider::SEEDPORTER`]) and carries seeds ([`GutSeeds::SEEDPORTER`]); diet
            // [fruit], diurnal, founded at its food.
            Founder::Seedporter => {
                let grazer = FounderPhysiology::derived(Founder::Browser, clocks);
                let shredder = FounderPhysiology::derived(Founder::Blind, clocks);
                let spec = derive::animal_spec(Founder::Seedporter).expect("Seedporter has an AnimalSpec");
                let mut core = grazer.core;
                core.scale_mass(SEEDPORTER_VOLUME_RATIO);
                // ECO-C3: twin birth cost (2 × 1.8 × 0.055 = 19.8% body_max) fits comfortably inside reserve_cap 0.25.
                core.body_min = 0.055 * core.body_max;
                core.birth_cost = 1.8 * core.body_min;
                core.reserve_cap = 0.25;
                core.fuel_cap = 0.10;
                core.lifespan_median_s = derive::lifespan_median_s(spec, clocks);
                core.growth_max_per_s = derive::growth_max_per_s(core.body_max, core.body_min, spec, clocks);
                core.reproduction.surplus_floor = 0.10 * core.reserve_cap * core.body_max;
                core.reproduction.gestation_s = 0.35 * clocks.bio_year_s;
                core.reproduction.birth_interval_s = 0.15 * clocks.bio_year_s;
                core.reproduction.surplus_hold_s = 0.02 * clocks.bio_year_s;
                core.reproduction.young_per_birth = 2;
                core.maintenance_per_s = derive::maintenance_per_s(spec, clocks);
                FounderPhysiology {
                    core,
                    adult_length_m: 0.5,
                    adult_width_m: 0.25,
                    adult_height_m: 0.2,
                    // GAIT (Wrysk 2026-10-06: "a bit below veilhound when on the ground"):
                    // 0.85 × the Veilhound's 1.4 m/s cruise, 1.19 m/s on its 0.5 m, ≈ 2.4
                    // BL/s. It climbs at `climb_speed_fraction` (0.5) of this, slower than it
                    // walks, and glides at its glider's `glide_speed_fraction` × this.
                    cruise_body_lengths_per_s: 0.85 * 1.4 / 0.5,
                    // Half its length up or down in a stride; it does not climb terrain
                    // walls (stems and vine faces are its climbing, [`Glider`]).
                    step_up_m: 0.25,
                    step_down_m: 0.25,
                    climbs_walls: false,
                    wall_climb_cost_factor: shredder.wall_climb_cost_factor,
                    climb_speed_fraction: 0.5,
                    // Fruit at [`FRUIT_YIELD`]; every other class carries the foliage
                    // yield so none is a silent zero.
                    yield_by_food: {
                        let mut y = [FOLIAGE_YIELD; crate::Food::COUNT];
                        y[crate::Food::Fruit.index()] = FRUIT_YIELD;
                        y[crate::Food::Larva.index()] = LARVA_YIELD;
                        // MEAT-VH (web-solve-c, Wrysk 2026-11-03).
                        y[crate::Food::Carrion.index()] = MEAT_YIELD;
                        y
                    },
                    active: crate::Activity::Leaning,
                    // LARVA (Wrysk 2026-10-12, decision 4: "b+c"): it eats the bellwing's
                    // larvae on vines and vaulttree crowns.
                    diet: crate::Diet::of(&[crate::Food::Fruit, crate::Food::Carrion, crate::Food::Larva]),
                    // LARVA §4: caterpillars are cryptic, found by close visual search
                    // (primates and birds glean them from leaves at arm's length): seen
                    // within 2 m (Wrysk 2026-10-12: "about 2m spotting larvae").
                    larva_sight_m: 2.0,
                    // A sixth of one grown larva (~0.07): a host holding a single grown
                    // larva is eaten near the gut's rate once found; the finding is the walk
                    // and the climb.
                    larva_bite_half_stock: Some(5.0e-4),
                    catch_bellwings: true,
                    opportunist: true,
                    catch_foray_m: 5.0,
                    // SEEDPORTER-POLLEN (Wrysk 2026-10-09): the vine flowers it climbs over or
                    // brushes past are pollinated by the pollen it brings from others.
                    pollen_by_contact: true,
                    // LANTERNJAW-LIFE (Wrysk 2026-10-10: "seedporters should also eat the
                    // juveniles if they are small enough"): the bellwing and a free
                    // lanternjaw juvenile no heavier than itself — window 1.0 (was 4.0; the
                    // largest bellwing, 0.03, is under its smallest body, 0.036, so every
                    // bellwing it took it still takes). A grown lanternjaw is formidable
                    // (`adult_size_window_factor`) and never in it.
                    // SP-SHREDDER (Wrysk 2026-10-10): littershredders are also
                    // opportunistic prey; the same size, reach and gain gates apply.
                    hunter: Some(Hunter {
                        // COLONIST-BODY: no colonist (it catches small prey; the colonist is a
                        // 1 m body).
                        prey: [true, false, true, false, false, false, true, false, false, false, false, false, false],
                        strike_power: 4.0,
                        prey_max_ratio: 1.0,
                        prey_min_body_ratio: 0.0,
                        strike_reach_length_fraction: 0.8,
                        jaw_band_height_fraction: 2.0,
                        vertical_reach_m: 0.0,
                        jaw_forward_length_fraction: 0.5,
                        strike_warning_scale: 1.0,
                        windup_s: 0.1,
                        lunge_s: 0.15,
                        recovery_s: 1.0,
                        strike_cost_s: 2.0,
                        lure_power: 0.0,
                        prey_weight: [1.0; Founder::COUNT],
                        prey_juveniles_only: [false; Founder::COUNT],
                        prey_ashore_only: [false; Founder::COUNT],
                        lunge_blocks: false,
                        leaves_own_dead: false,
                    }),
                    founding: Founding::Bodies,
                    founding_site: FoundingSite::AtFood,
                    founding_count: 0,
                    // ECO-C1 (1 org = 1 kg dry): taste reads fruit against a lanternberry crop (~0.002 kg dry).
                    taste_reference: Some(0.002),
                    glider: Some(Glider::SEEDPORTER),
                    gut_seeds: Some(GutSeeds::SEEDPORTER),
                    // FRUIT-FAST (ECO-C1, 1 org = 1 kg dry): ~1/8 of an average fruiting vine face.
                    fruit_bite_half_stock: Some(2.0e-6),
                    // A fruit patch worth ~2 upkeep rates is still food: the full gut
                    // rate is ~45 upkeep rates, so leave below 5%, not the grazer's 50%.
                    give_up_fraction: Some(0.05),
                    motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                    // Fruit: k 0.05 (Stage B P4).
                    gut: Gut::of(0.05, 60.0),
                    ..grazer
                }
            }
            // The chorister (roster R3, Brief R3; predation-and-flight §2.10, §2.14;
            // organism-large-animals §5): a diurnal pack hunter on the lanternjaw's hunter
            // table and strike machinery, built from the lanternjaw by **body volume**, as
            // R1 built the capgnawer and the loftstrider.
            //
            // Volume ratio: 1.4 × 0.35 × 0.6 m over the lanternjaw's 1.0 × 0.25 × 0.45 m,
            // **r ≈ 2.61** ([`CHORISTER_VOLUME_RATIO`]; the 0.8 m tail is geometry only).
            // Stocks and absolute rates are the lanternjaw's × r
            // ([`SpeciesConfig::scale_mass`]); the reserve cap is a fraction of body, so it
            // stays. Specific upkeep is **twice** the lanternjaw's (§2.14: "a higher
            // upkeep"), and the motor keeps the lanternjaw's rule (full cruise at its basal
            // rate). Live birth on the grazers' placeholder clocks, the newborn's package
            // twice its `body_min` (the frondgrazer's ratio); the litter, its interval and
            // the breeder are the pack's ([`Pack`]).
            Founder::Chorister => {
                let lj = FounderPhysiology::derived(Founder::Lanternjaw, clocks);
                let spec = derive::animal_spec(Founder::Chorister).expect("Chorister has an AnimalSpec");
                let mut core = lj.core;
                // ECO-C3: altricial pup (3.5% of adult mass) so a full 4-pup litter (4 × 1.8 × 3.5% = 25.2% body_max)
                // fits cleanly inside the tightened reserve_cap 0.35 alongside surplus_floor.
                core.body_min = 0.035 * 0.035;
                core.birth_body = 0.021;
                core.reproduction = Reproduction::LIVE_BIRTH_PLACEHOLDER;
                core.birth_cost = 1.8 * core.body_min;
                core.reserve_cap = 0.35;
                core.fuel_cap = 0.10;
                core.scale_mass(CHORISTER_VOLUME_RATIO);
                core.lifespan_median_s = derive::lifespan_median_s(spec, clocks);
                core.growth_max_per_s = derive::growth_max_per_s(core.body_max, core.body_min, spec, clocks);
                core.maintenance_per_s = derive::maintenance_per_s(spec, clocks);
                core.reproduction.surplus_floor = 0.10 * core.reserve_cap * core.body_max;
                // ECO-C4a (Wrysk 2026-12-02): one litter per pack per 8-hour biological year at
                // most, conceived within 2.0 world days (24 min) after a Core dry season ends
                // (falling back to biological-year phase 0.20..0.35 when dry seasons are off),
                // wolf-like gestation (0.18 yr) at raised pregnancy upkeep.
                core.reproduction.gestation_s = 0.18 * clocks.bio_year_s;
                core.reproduction.birth_interval_s = 0.10 * clocks.bio_year_s;
                core.reproduction.surplus_hold_s = 0.02 * clocks.bio_year_s;
                core.reproduction.litters_per_year = 1;
                core.reproduction.breeding_phase = 0.2;
                core.reproduction.breeding_window = 0.15;
                core.reproduction.breeding_after_dry_days = 2.0;
                core.reproduction.gestation_upkeep_factor = CHORISTER_PREGNANCY_UPKEEP;
                let maint = core.maintenance_per_s;
                FounderPhysiology {
                    core,
                    cruise_body_lengths_per_s: 1.0,
                    motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                    // Its own height both ways, the lanternjaw's rule.
                    step_up_m: 0.6,
                    step_down_m: 0.6,
                    adult_length_m: 1.4,
                    adult_width_m: 0.35,
                    adult_height_m: 0.6,
                    // RHYTHMS-CADENCE: any hour, long rests ([`crate::rhythm::rhythm_of`]).
                    active: crate::Activity::Leaning,
                    lure_daylight: false,
                    // The lanternjaw's strike table, no lure, its own list (§2.14): the
                    // frondgrazer, the loftstrider (only a pack's window takes an adult),
                    // the lanternjaw, a grounded seedporter, and (the detritus web D2) a
                    // bellwing at rest in reach. COLONIST-BODY: the colonist, like any
                    // animal, in its size window.
                    hunter: Some(Hunter {
                        prey: [false, true, true, false, true, false, true, true, false, false, true, false, false],
                        lure_power: 0.0,
                        vertical_reach_m: 2.25,
                        // The lanternjaw's strike, not its diet (LANTERNJAW-DIET).
                        prey_weight: [1.0; Founder::COUNT],
                        prey_juveniles_only: [false; Founder::COUNT],
                        prey_ashore_only: [false; Founder::COUNT],
                        // VH-TACTICS: an adult between a hound and a calf takes or blocks
                        // its lunge.
                        lunge_blocks: true,
                        // BONDS stage 1: hounds don't eat hounds.
                        leaves_own_dead: true,
                        // ARRIVAL-2: nothing under 0.05 of its adult size: no bellwing;
                        // seedporters and lanternjaws stay prey.
                        prey_min_body_ratio: 0.05,
                        ..Hunter::LANTERNJAW
                    }),
                    diet: crate::Diet::only(crate::Food::Carrion),
                    founding: Founding::Pack,
                    founding_site: FoundingSite::AtFood,
                    founding_count: 0,
                    founding_per_world: true,
                    arrival_group: 0,
                    arrival_effort: DEFAULT_ARRIVAL_EFFORT,
                    pack: Some(Pack::chorister_derived(clocks, maint)),
                    social: Some(crate::Social::VEILHOUND),
                    // Built on the lanternjaw, but no formidable adult (LANTERNJAW-LIFE)
                    // and no counter-strike (HUNT-ESCAPE).
                    adult_size_window_factor: 1.0,
                    counter: None,
                    // An endotherm-like sleeper, not the lanternjaw's 0.3 (1a).
                    sleep_upkeep: derive::sleep_upkeep(spec.endotherm, clocks),
                    gut: Gut { mass_exponent: 0.65, ..Gut::of(0.20, 300.0) },
                    yield_by_food: {
                        let mut y = [LITTER_YIELD; crate::Food::COUNT];
                        y[crate::Food::Carrion.index()] = 0.82;
                        y
                    },
                    ..lj
                }
            }
            // COLONY C1 (`design/colony-plan-2026-10-18.md` §2, §3): the tree-guard colony, one
            // sessile body per colony. Placeholder physiology on the littershredder's table:
            // only the numbers the colony reads are its own, all from its table
            // (`fauna.colony.*`, [`crate::colony::ColonyTable`]) at its live mass (its
            // `gut_mass_factor` makes the shipped scale 1). The shared upkeep, gut, growth and
            // reproduction never run for an anchored body; its own budget is C2's.
            // - `body_min` the floor of `min_workers`, `birth_body` a bud's `found_workers`,
            //   `body_max` twice the split (a placeholder ceiling, read by no colony rule);
            // - the life cap (§12.4, the coordinator's call 2026-10-18): a ~48 h median, drawn
            //   on the lifespan law as every body's ([`crate::draw_lifespan_ticks`]);
            // - founding `PerHost` (C3): one colony per crowned vaulttree and uncovered big
            //   vine while `fauna.colony.found_per_host` is on (the default); `founding_count`
            //   stays 0 and is not read.
            Founder::Colony => {
                let mut shredder = FounderPhysiology::derived(Founder::Blind, clocks);
                // Keep the colony's unused litter yield independent of the shredder's diet.
                shredder.yield_by_food[crate::Food::Litter.index()] = LITTER_YIELD;
                let t = derive::colony_derived(clocks);
                let mut core = shredder.core;
                core.body_min = t.min_workers * t.worker_organic;
                core.birth_body = t.found_workers * t.worker_organic;
                core.birth_cost = core.birth_body;
                core.body_max = 2.0 * t.split_workers * t.worker_organic;
                core.reproduction.surplus_floor = core.birth_body;
                core.reproduction.egg_organic = core.body_min;
                core.lifespan_median_s = derive::colony_lifespan_s(clocks);
                FounderPhysiology {
                    core,
                    // Physical placeholders (undrawn; the look is Wrysk's): the nest's extent.
                    adult_length_m: 0.5,
                    adult_width_m: 0.5,
                    adult_height_m: 0.5,
                    active: crate::Activity::Always,
                    diet: crate::Diet::only(crate::Food::Larva),
                    founding: crate::Founding::PerHost,
                    founding_count: 0,
                    hunter: None,
                    larva: None,
                    nest: None,
                    // TEMPERAMENT: a colony's dials are off (it is a nest, not a body with a
                    // character); its bodies carry `Temperament::NEUTRAL`.
                    temperament: crate::TemperamentTable::inert(),
                    ..shredder
                }
            }
            // **The colonist** (COLONIST-BODY; roadmap §5 P0, §8 Q1–Q2): a biped settler about
            // 1 m and ~13 kg, built from the frondgrazer by **mass** ([`COLONIST_MASS_RATIO`],
            // the grazer's org-units per kilogram, its size class) and from the seedporter's
            // forager and fruit gut. Every number is a plausible start, untuned:
            // - body 0.25 × 0.25 × 1.0 m (2 × 2 × 8 cells of 0.125 m: Wrysk's "1 m, 8 voxels
            //   tall"); it walks, never climbs walls or stems, and does not glide;
            // - cruise one **height** a second (1 m/s; "pace in body lengths": an upright
            //   body's length is its height), 4 of its 0.25 m box lengths;
            // - an omnivore: fruit and meat (carrion), both at the fruit's yield, on the
            //   seedporter's fruit stomach (k 0.05) with the GUT-MASS ceiling at 7× its upkeep
            //   ([`gut_mass_gut`]); a stored meal is the colony layer's (later);
            // - upkeep [`DAILY_COLONIST`], its life [`LIFE_COLONIST_DAYS`];
            // - it **does not breed** by the animal rule (`reproduction.breeds` off): its
            //   colony's people are the colony layer's (later), and a newborn would be no
            //   colonist;
            // - founded nowhere (`founding_count` 0): a god tool places it
            //   (`cubarium_voxel_colony::spawn_colonist`).
            Founder::Colonist => {
                let grazer = FounderPhysiology::derived(Founder::Browser, clocks);
                let sp = FounderPhysiology::derived(Founder::Seedporter, clocks);
                let spec = derive::animal_spec(Founder::Colonist).expect("Colonist has an AnimalSpec");
                let mut core = grazer.core;
                core.scale_mass(COLONIST_MASS_RATIO);
                core.reserve_cap = 0.25;
                core.fuel_cap = 0.10;
                core.maintenance_per_s = derive::maintenance_per_s(spec, clocks);
                core.lifespan_median_s = derive::lifespan_median_s(spec, clocks);
                core.growth_max_per_s = derive::growth_max_per_s(core.body_max, core.body_min, spec, clocks);
                core.reproduction.breeds = false;
                FounderPhysiology {
                    core,
                    adult_length_m: 0.25,
                    adult_width_m: 0.25,
                    adult_height_m: 1.0,
                    // Its eyes near the top of its height; its hands reach a fifth above its
                    // head and an arm's 0.25 m ahead of its feet.
                    eye_height_fraction: 0.9,
                    mouth_ceiling_fraction: 1.2,
                    mouth_floor_fraction: 0.0,
                    mouth_reach_length_fraction: 1.0,
                    contact_height_fraction: CONTACT_HEIGHT_FRACTION,
                    cruise_body_lengths_per_s: 1.0 / 0.25,
                    yaw_cap_rad_per_s: 2.0,
                    // A knee-high step (two cells) up; down half its height.
                    step_up_m: 0.25,
                    step_down_m: 0.5,
                    climbs_walls: false,
                    wall_climb_cost_factor: WALL_CLIMB_COST_FACTOR,
                    climb_speed_fraction: 0.5,
                    // It wades to its waist and drowns under its own height.
                    wade_height_fraction: 0.5,
                    drown_height_fraction: 1.0,
                    drown_after_s: DROWN_AFTER_S,
                    yield_by_food: {
                        let mut y = [FOLIAGE_YIELD; crate::Food::COUNT];
                        y[crate::Food::Fruit.index()] = 0.70;
                        y[crate::Food::Carrion.index()] = MEAT_YIELD;
                        y
                    },
                    diet: crate::Diet::of(&[crate::Food::Fruit, crate::Food::Carrion]),
                    active: crate::Activity::Leaning,
                    // Nothing of the seedporter's catch, pollen, larvae or seeds: it hunts
                    // nothing (hunting is a colony job, later).
                    hunter: None,
                    catch_bellwings: false,
                    scavenge_carrion: false,
                    opportunist: false,
                    pollen_by_contact: false,
                    larva_sight_m: 0.0,
                    larva_bite_half_stock: None,
                    glider: None,
                    gut_seeds: None,
                    // No shield.
                    armour: 0.0,
                    agility: 0.5,
                    counter: None,
                    founding: Founding::Bodies,
                    founding_site: FoundingSite::AtFood,
                    founding_count: 0,
                    egg_site: EggSite::Litter,
                    motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                    // Fruit/meat: k 0.05 (Stage B P4).
                    gut: Gut::of(0.05, 60.0),
                    organ_structure_fraction: 0.10,
                    ..sp
                }
            }
            // **The rimling** (RS-SEAMS; design note 2026-12-03): a counted lineage
            // ([`Founding::Pods`]) that never has a body, so most of this table is never read
            // by a body rule; it is the lineage's numbers for its stocks (the larva field, the
            // soil eggs and the pods) and keeps the per-founder tables complete. The bellwing's
            // flyer table at a tenth of its mass ([`RIMLING_MASS_RATIO`]: 0.3 g dry); a leaf
            // eater keeping leaf at the other leaf-eaters' yield (the note's 0.45); its own
            // upkeep and its short adult life ([`derive::animal_spec`]); it never breeds by
            // the animal rule; its young live in the larva field (RS-RIMLING).
            Founder::Rimling => {
                let bellwing = FounderPhysiology::derived(Founder::Bellwing, clocks);
                let spec = derive::animal_spec(Founder::Rimling).expect("Rimling has an AnimalSpec");
                let mut core = bellwing.core;
                core.scale_mass(RIMLING_MASS_RATIO);
                core.lifespan_median_s = derive::lifespan_median_s(spec, clocks);
                core.maintenance_per_s = derive::maintenance_per_s(spec, clocks);
                core.growth_max_per_s = derive::growth_max_per_s(core.body_max, core.body_min, spec, clocks);
                core.reproduction.breeds = false;
                FounderPhysiology {
                    core,
                    // About 1.5 cm long: a small beetle or a leafhopper.
                    adult_length_m: 0.015,
                    adult_width_m: 0.01,
                    adult_height_m: 0.006,
                    // 80 lengths a second, 1.2 m/s: a small insect's flight (unread by a pod,
                    // which has its own speed knob).
                    cruise_body_lengths_per_s: 80.0,
                    yield_by_food: [FOLIAGE_YIELD; crate::Food::COUNT],
                    diet: crate::Diet::only(crate::Food::Foliage),
                    active: crate::Activity::Diurnal,
                    active_window: crate::ActiveWindow::default(),
                    founding: Founding::Pods,
                    founding_site: FoundingSite::AtFood,
                    founding_count: arrival_group_of(founder),
                    // Its eggs lie in the soil ([`crate::rimling_eggs`]), never laid by a body.
                    egg_site: EggSite::Litter,
                    // RS-RIMLING: its young on any leafy plant ([`crate::larva::Larva::RIMLING`]).
                    larva: Some(crate::larva::Larva::RIMLING),
                    nest: None,
                    sleep_upkeep: derive::sleep_upkeep(spec.endotherm, clocks),
                    motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                    ..bellwing
                }
            }
            // **The skewgaze** (RS-SEAMS; design note 2026-12-03; plan §2 "Skewgaze"): a jay-size
            // bird, 80 g live and 24 g dry, as ordinary animal bodies. The bellwing's flyer table
            // at eight times its mass ([`SKEWGAZE_MASS_RATIO`]) on a box twice as long; an
            // endotherm by day ([`derive::animal_spec`]: upkeep, motor, a 3-year median life);
            // diet rimlings (taken as [`crate::Food::Larva`], kept at the note's 0.80) and fruit
            // (its fallback, at the fruit yield). Generic reproduction off: it nests, as the
            // bellwing does, and its nest table (`nest`) is left for the next package. Every
            // number is a starting knob in the registry (`fauna.founders.skewgaze.*`).
            Founder::Skewgaze => {
                let bellwing = FounderPhysiology::derived(Founder::Bellwing, clocks);
                let spec = derive::animal_spec(Founder::Skewgaze).expect("Skewgaze has an AnimalSpec");
                let mut core = bellwing.core;
                core.scale_mass(SKEWGAZE_MASS_RATIO);
                core.lifespan_median_s = derive::lifespan_median_s(spec, clocks);
                core.maintenance_per_s = derive::maintenance_per_s(spec, clocks);
                core.growth_max_per_s = derive::growth_max_per_s(core.body_max, core.body_min, spec, clocks);
                // It breeds only through its nest (the next package), as the bellwing does.
                core.reproduction.breeds = false;
                FounderPhysiology {
                    core,
                    // Twice the bellwing's box (8x its mass): 0.25 x 0.25 x 0.125 m.
                    adult_length_m: 0.25,
                    adult_width_m: 0.25,
                    adult_height_m: 0.125,
                    // 12 lengths a second, 3 m/s: fast enough to close on a pod (a starting knob).
                    cruise_body_lengths_per_s: 12.0,
                    yield_by_food: {
                        let mut y = [FOLIAGE_YIELD; crate::Food::COUNT];
                        // The note's kept share of a rimling (0.80) and of fruit.
                        y[crate::Food::Larva.index()] = 0.80;
                        y[crate::Food::Fruit.index()] = FRUIT_YIELD;
                        // RS-SKEWGAZE: a small animal it takes (a littershredder, a free
                        // lanternjaw young) is eaten from its kill, booked as carrion: kept at
                        // the rimling's 0.80 (the note's carrion-eaters, 0.75 to 0.82).
                        y[crate::Food::Carrion.index()] = 0.80;
                        y
                    },
                    diet: crate::Diet::of(&[crate::Food::Larva, crate::Food::Fruit]),
                    active: crate::Activity::Diurnal,
                    active_window: crate::ActiveWindow::default(),
                    founding: Founding::Bodies,
                    founding_site: FoundingSite::NearNectar,
                    founding_per_world: true,
                    founding_count: arrival_group_of(founder),
                    // Unread: it never lays by the animal rule.
                    egg_site: EggSite::Litter,
                    larva: None,
                    // RS-SEAMS: the nest table is the next package's (`crate::nesting`).
                    nest: None,
                    sleep_upkeep: derive::sleep_upkeep(spec.endotherm, clocks),
                    motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                    // Fruit and prey: k 0.05, tau 60 s (the fruit eaters' gut).
                    gut: Gut::of(0.05, 60.0),
                    heal_cost: None,
                    // RS-SKEWGAZE-FIX: its nest is in a crowned vaulttree's crown (up to 6.5 m
                    // tall, the flora's `crown_height_m`), so its ceiling over the ground is a
                    // full-grown vaulttree's height, not the hummingbird's 2.5 m: under that it
                    // could not be placed at, fly to or feed at its own nest (a starting knob).
                    flight: bellwing.flight.map(|f| Flight { band_max_m: SKEWGAZE_BAND_MAX_M, ..f }),
                    ..bellwing
                }
            }
            Founder::RippleSnail => {
                let shredder = FounderPhysiology::derived(Founder::Blind, clocks);
                let spec = derive::animal_spec(Founder::RippleSnail).expect("RippleSnail has an AnimalSpec");
                let mut core = shredder.core;
                core.scale_mass(RIPPLE_SNAIL_VOLUME_RATIO);
                core.maintenance_per_s = derive::maintenance_per_s(spec, clocks);
                core.growth_reserve_floor = SMALL_YOUNG_GROWTH_RESERVE_FLOOR;
                // Film is fresh tissue: the browser's foliage yield. The other foods are
                // not its diet and carry the same number so none is a silent zero.
                let film_yield = CAP_FILM_YIELD;
                FounderPhysiology {
                    core,
                    // Its own rule (night and after rain, `Amphibious`): not a leaning.
                    active: crate::Activity::Nocturnal,
                    adult_length_m: 0.19,
                    adult_width_m: 0.19,
                    adult_height_m: 0.063,
                    // Slow: 0.3 body lengths a second.
                    cruise_body_lengths_per_s: 0.3,
                    yield_by_food: [film_yield; crate::Food::COUNT],
                    diet: crate::Diet::only(crate::Food::Film),
                    aquatic: true,
                    water_margin_m: 0.25,
                    amphibious: Some(Amphibious::RIPPLE_SNAIL),
                    egg_site: EggSite::Shore,
                    taste_reference: None,
                    founding: Founding::Bodies,
                    founding_site: FoundingSite::AtFood,
                    founding_count: 0,
                    motor_respiration_per_s: derive::motor_respiration_per_s(spec, clocks),
                    // Film: k 0.020, exp 0.55 (Stage B P4).
                    gut: Gut { mass_exponent: 0.55, ..Gut::of(0.020, 120.0) },
                    // CARE-COSTS (ECO-C3): +30% of awake upkeep at full healing speed.
                    heal_cost: Some(derive::heal_cost_for(spec, clocks)),
                    ..shredder
                }
            }
        }
    }

    /// Taste's food-unit reference: the lineage's override or its default food stock.
    /// `emit_reference` is retained in the API for callers; scent emission does not
    /// set the mouth's food reference (`manifest::TASTE_REFERENCE_RULE`).
    pub fn taste_reference_stock(&self, _emit_reference: f64) -> f64 {
        self.taste_reference.unwrap_or(self.taste_reference_food)
    }

    /// Taste's reference stock **on a world** of cell edge `voxel_m` under the plant layer's
    /// `flora` config (roster mechanics, the coordinator's item 6): a lineage that eats
    /// only film and sets no `taste_reference` tastes against one site's film capacity,
    /// `film_capacity_per_m2 × voxel_m²` (`manifest::TASTE_REFERENCE_FILM_RULE`), so a full
    /// site tastes 1 on any grid; every other lineage is [`Self::taste_reference_stock`].
    pub fn taste_reference_on(&self, emit_reference: f64, voxel_m: f64, flora: &cubarium_voxel_flora::FloraConfig) -> f64 {
        match self.taste_reference {
            None if self.diet == crate::Diet::only(crate::Food::Film) => flora.film_capacity_per_m2 * voxel_m * voxel_m,
            _ => self.taste_reference_stock(emit_reference),
        }
    }

    /// Total structure a `core` non-sensory budget buys, with sensor allocation `f`:
    /// `core / (1 − f)`. A caller sizing a founder body from a core budget introduces
    /// this much; the sensor share is inside it, counted once.
    pub fn total_structure_for_core(core: f64, fraction: f64) -> f64 {
        debug_assert!(fraction.is_finite() && fraction >= 0.0 && fraction < 1.0);
        core / (1.0 - fraction)
    }

    /// The step up and step down in whole voxels of `voxel_m`, each rounded **down**
    /// ([`step_voxels`]): a riser of `k` voxels is a step when `k · voxel_m` is within the
    /// limit. The browser's 0.375 m is three 0.125 m voxels and one 0.25 m voxel, never
    /// two.
    pub fn step_limits(&self, voxel_m: f64) -> StepLimits {
        StepLimits {
            up: step_voxels(self.step_up_m, voxel_m),
            down: step_voxels(self.step_down_m, voxel_m),
        }
    }

    /// The deepest standing water `body` walks into: `wade_height_fraction × height`, or
    /// any depth for an [`FounderPhysiology::aquatic`] body.
    pub fn wade_depth_m(&self, body: &Body) -> f64 {
        // An aquatic body (roster R2b) walks into any depth: no wade refusal.
        if self.aquatic {
            return f64::INFINITY;
        }
        self.wade_height_fraction * body.height_m
    }

    /// Standing water deeper than this over its feet is water `body` is under:
    /// `drown_height_fraction × height`.
    pub fn drown_depth_m(&self, body: &Body) -> f64 {
        self.drown_height_fraction * body.height_m
    }

    /// [`FounderPhysiology::drown_after_s`] in whole ticks, never below one.
    pub fn drown_ticks(&self) -> u64 {
        cubarium_voxel::ticks_at_least_one(self.drown_after_s)
    }

    /// The assimilation yield this lineage gets out of one food class (decisions §3).
    pub fn yield_for(&self, food: crate::Food) -> f64 {
        self.yield_by_food[food.index()]
    }

    /// The share of `food`'s protein N the gut absorbs ([`FounderPhysiology::protein_digestibility`]).
    pub fn digestibility_for(&self, food: crate::Food) -> f64 {
        self.protein_digestibility[food.index()]
    }

    /// The stock scale used by both a bite and its giving-up offer, raw org-units.
    pub fn bite_half_stock_for(&self, food: crate::Food) -> f64 {
        if food == crate::Food::Fruit {
            self.fruit_bite_half_stock.unwrap_or(self.core.bite_half_stock)
        } else if food == crate::Food::Larva {
            self.larva_bite_half_stock.unwrap_or(self.core.bite_half_stock)
        } else {
            self.core.bite_half_stock
        }
    }

    /// The sensor/organ share of a total structure stock — a view onto the one body
    /// ledger, never a second stock.
    pub fn sensor_structure(&self, total_body: f64) -> f64 {
        self.organ_structure_fraction * total_body.max(0.0)
    }

    /// Physical size in x1 structural units, independent of the demand scale.
    /// Cross-animal size windows and damage use this; energy budgets use organic units.
    pub fn size(&self, body_organic: f64) -> f64 {
        body_organic / self.mass_scale
    }

    /// The adult's geometry: the authored dimensions, and the anchors as fractions of
    /// them.
    pub fn adult_body(&self) -> Body {
        self.body_scaled(1.0)
    }

    /// The geometry of a body holding `body_organic` of structure: the adult's
    /// dimensions times `(body / body_max)^(1/3)` (decisions §1), so a newborn browser
    /// at `body_min` is 0.46 of the adult's length. Growth changes geometry only; no
    /// rate reads this. Body and body_max share the demand scale, so it cancels here.
    pub fn body_at(&self, body_organic: f64) -> Body {
        let max = self.core.body_max;
        let fraction = if max.is_finite() && max > 0.0 && body_organic.is_finite() {
            (body_organic / max).clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.body_scaled(fraction.cbrt())
    }

    fn body_scaled(&self, scale: f64) -> Body {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            0.0
        };
        let length_m = self.adult_length_m * scale;
        let width_m = self.adult_width_m * scale;
        let height_m = self.adult_height_m * scale;
        Body {
            length_m,
            width_m,
            height_m,
            eye_m: self.eye_height_fraction * height_m,
            mouth_floor_m: self.mouth_floor_fraction * height_m,
            mouth_ceiling_m: self.mouth_ceiling_fraction * height_m,
            contact_m: self.contact_height_fraction * height_m,
            mouth_reach_m: self.mouth_reach_length_fraction * length_m,
        }
    }
}

/// One tick's resolved motion, for the interval feedback. Attempted and delivered are
/// recorded separately: a wall-constrained attempt is attempted in full and delivered
/// short.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Motion {
    /// Requested equivalent displacement this tick: `(|v| + r·|yaw rate|) · dt`.
    pub attempted_equivalent: f64,
    /// Delivered equivalent displacement this tick: the distance actually covered plus
    /// the footprint radius times the turn actually made.
    pub delivered_equivalent: f64,
    /// Metres actually covered along the heading (unsigned; forward effort has no
    /// reverse).
    pub delivered_forward: f64,
    /// Radians actually turned, signed.
    pub delivered_turn: f64,
    /// A sub-step was refused (wall, drop, water, the strip's ends) or a clamp at the
    /// `z` ends delivered less than its step asked for.
    pub blocked: bool,
}

/// Resolve one tick of held actions against the continuous pose: turn, then sweep the
/// footprint forward in bounded sub-steps. `pose` is advanced in place; nothing here
/// reads a target, a stock or a route.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_motion(
    view: &VoxelView<'_>,
    pose: &mut crate::Pose,
    standing_y: &mut u32,
    manifest: &Manifest,
    body: &Body,
    wade_depth_m: f64,
    step_limits: StepLimits,
    wall_friction: f64,
    held: Actions,
) -> Motion {
    resolve_motion_in(
        view,
        pose,
        standing_y,
        manifest,
        body,
        wade_depth_m,
        step_limits,
        wall_friction,
        held,
        None,
    )
}

/// [`resolve_motion`] for a body that may be **water-bound** (roster R2b) or
/// **amphibious** (AMPHIBIOUS-SNAIL): with a [`WaterRule`] set, a sub-step onto another
/// support face is refused, the way a wall refuses one, unless the rule admits that face
/// (standing water within the margin, or for an amphibious body ground wet enough). A
/// body already stranded on a face the rule refuses is not held: it may walk anywhere, so
/// it can find its way back.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_motion_in(
    view: &VoxelView<'_>,
    pose: &mut crate::Pose,
    standing_y: &mut u32,
    manifest: &Manifest,
    body: &Body,
    wade_depth_m: f64,
    step_limits: StepLimits,
    wall_friction: f64,
    held: Actions,
    water_rule: Option<WaterRule>,
) -> Motion {
    // DOOR-ROUTE: the motor's solid test is the lineage's passage predicate, the one its
    // route graph reads (`crate::passage_view`): a door is void to the colonist alone, and
    // every sub-step, bisection and slide below reads this view.
    let open = crate::passage_view(view, manifest.founder.passes_doors());
    let view = &open;
    // A stranded body is not held to the margin (it would never move again).
    let water_rule = water_rule.filter(|rule| {
        pose.column_in(view.config.voxel_m, view.config.wrap())
            .is_some_and(|(cx, cz)| {
                let cx = cx.rem_euclid(i64::from(view.config.width));
                rule.admits(view, cx, *standing_y, cz)
            })
    });
    let r = body.footprint_radius();
    let headroom = body.headroom_voxels(view.config.voxel_m);
    let v_req = held.forward * manifest.cruise_m_per_s;
    let yaw_rate = held.turn * manifest.yaw_cap_rad_per_s;
    let attempted = (v_req.abs() + r * yaw_rate.abs()) * DT;

    // Turn first; the sweep then runs along the heading the body now faces.
    let dyaw = yaw_rate * DT;
    pose.heading_rad = (pose.heading_rad + dyaw).rem_euclid(std::f64::consts::TAU);

    // Bounded sub-steps of at most one footprint radius: the overlap window of a
    // one-voxel wall is `voxel + 2r` wide and the sub-step is `r`, so no endpoint can
    // skip past it. A refused step is followed by a bisection that presses the body up
    // to the obstruction — a body stands against a wall at the wall's face, not a
    // sub-step short of it — and the sweep stops there: the rest of the request was
    // attempted and is paid for, but is not delivered.
    let mut moved = 0.0;
    let mut blocked = false;
    let mut left = v_req * DT;
    // The heading is fixed for the sweep: its unit vector is taken once, not per probe.
    let dir = (pose.heading_rad.sin(), pose.heading_rad.cos());
    while left > 1e-12 {
        let step = left.min(r);
        match step_advance(
            view,
            pose,
            standing_y,
            dir,
            step,
            r,
            wade_depth_m,
            headroom,
            step_limits,
            water_rule,
        ) {
            Some(actual) => {
                moved += actual;
                left -= step;
                if actual < step - 1e-9 {
                    // A clamp at the strip's `z` ends: the world edge is a wall too.
                    blocked = true;
                }
            }
            None => {
                blocked = true;
                // Press the body up to the obstruction: bisect the largest still-valid
                // advance from where the sweep stopped, without committing the probes,
                // then take it once. The gap left under a wall is a few hundredths of
                // the footprint radius.
                let (px, pz) = (pose.x, pose.z);
                let y0 = *standing_y;
                let mut lo = 0.0;
                let mut hi = step;
                for _ in 0..24 {
                    let mid = (lo + hi) / 2.0;
                    if mid <= 1e-12 {
                        break;
                    }
                    if advance_candidate(
                        view,
                        px,
                        pz,
                        dir,
                        y0,
                        mid,
                        r,
                        wade_depth_m,
                        headroom,
                        step_limits,
                        water_rule,
                    )
                    .is_some()
                    {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                if lo > 1e-12 {
                    let (nx, nz, actual, ny) = advance_candidate(
                        view,
                        px,
                        pz,
                        dir,
                        y0,
                        lo,
                        r,
                        wade_depth_m,
                        headroom,
                        step_limits,
                        water_rule,
                    )
                    .expect("the bisection's best advance is valid");
                    pose.x = nx;
                    pose.z = nz;
                    *standing_y = ny;
                    moved += actual;
                }
                moved += wall_slide(
                    view,
                    pose,
                    standing_y,
                    dir,
                    (left - lo) * (1.0 - wall_friction.clamp(0.0, 1.0)),
                    r,
                    wade_depth_m,
                    headroom,
                    step_limits,
                    water_rule,
                );
                break;
            }
        }
    }
    Motion {
        attempted_equivalent: attempted,
        delivered_equivalent: moved + r * dyaw.abs(),
        delivered_forward: moved,
        delivered_turn: dyaw,
        blocked,
    }
}

/// **Wall slide** (crag fix 4): after a refused sub-step has pressed the body up to the
/// obstruction, the rest of the request, `budget` metres (already scaled by
/// `1 − wall_friction`), goes along the wall instead of being lost. Voxel walls are
/// axis-aligned, so the heading's two axis components are the candidate tangents: the
/// larger is tried first and the first one that advances at all takes the slide, swept
/// in sub-steps of at most `r` until it is spent or refused. A head-on walk has no
/// tangential component and does not move. The return is the slide's distance projected
/// onto the heading — the forward progress it delivered.
#[allow(clippy::too_many_arguments)]
fn wall_slide(
    view: &VoxelView<'_>,
    pose: &mut crate::Pose,
    standing_y: &mut u32,
    (fx, fz): (f64, f64),
    budget: f64,
    r: f64,
    wade_depth_m: f64,
    headroom: u32,
    step_limits: StepLimits,
    water_rule: Option<WaterRule>,
) -> f64 {
    if budget <= 1e-12 {
        return 0.0;
    }
    let mut axes = [((fx.signum(), 0.0), fx.abs()), ((0.0, fz.signum()), fz.abs())];
    if axes[1].1 > axes[0].1 {
        axes.swap(0, 1);
    }
    for (axis, share) in axes {
        let mut left = budget * share;
        if left <= 1e-12 {
            continue;
        }
        let mut slid = 0.0;
        while left > 1e-12 {
            let step = left.min(r);
            let Some(actual) =
                step_advance(
                view,
                pose,
                standing_y,
                axis,
                step,
                r,
                wade_depth_m,
                headroom,
                step_limits,
                water_rule,
            )
            else {
                break;
            };
            slid += actual;
            left -= step;
            if actual < step - 1e-9 {
                break;
            }
        }
        if slid > 0.0 {
            return slid * share;
        }
    }
    0.0
}

/// One bounded sub-step. `Some(actual)` hands back the distance actually covered — a
/// clamp at the strip's `z` ends delivers the short move it is — and `None` leaves the
/// pose untouched.
#[allow(clippy::too_many_arguments)]
fn step_advance(
    view: &VoxelView<'_>,
    pose: &mut crate::Pose,
    standing_y: &mut u32,
    dir: (f64, f64),
    step: f64,
    r: f64,
    wade_depth_m: f64,
    headroom: u32,
    step_limits: StepLimits,
    water_rule: Option<WaterRule>,
) -> Option<f64> {
    let (nx, nz, actual, ny) = advance_candidate(
        view,
        pose.x,
        pose.z,
        dir,
        *standing_y,
        step,
        r,
        wade_depth_m,
        headroom,
        step_limits,
        water_rule,
    )?;
    pose.x = nx;
    pose.z = nz;
    *standing_y = ny;
    Some(actual)
}

/// Whether the support face `(x, y, z)` has **standing water within `margin_m`** of it
/// (roster R2b, an aquatic body's margin): any support face whose centre is within
/// `margin_m` of this one's, itself included, holding standing water
/// ([`VoxelView::standing_depth_m`]) over it. Distances are centre to centre between
/// support faces, in metres; `x` wraps, `z` and `y` stop at the world's ends.
/// **Where a water-bound or amphibious body may step** ([`resolve_motion_in`]): a face with
/// standing water within `margin_m` ([`water_within`]), or, for an amphibious body out on
/// land (`land_moisture_min` set), a face whose [`ground_moisture`] is at least that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WaterRule {
    pub margin_m: f64,
    pub land_moisture_min: Option<f64>,
}

impl WaterRule {
    /// The rule of a lineage's physiology: `None` for a body that is not aquatic.
    pub(crate) fn of(phys: &FounderPhysiology) -> Option<WaterRule> {
        phys.aquatic.then(|| WaterRule {
            margin_m: phys.water_margin_m,
            land_moisture_min: phys.amphibious.filter(|a| a.on_land).map(|a| a.step_moisture_min),
        })
    }

    /// Whether the face `(x, y, z)` is one the body may step onto.
    pub(crate) fn admits(&self, view: &VoxelView<'_>, x: i64, y: u32, z: u32) -> bool {
        water_within(view, x, y, z, self.margin_m)
            || self.land_moisture_min.is_some_and(|m| ground_moisture(view, x, y, z) >= m)
    }
}

/// **The ground's moisture at a support face**, 0..1: 1 under any water on the face (a
/// shower's film included), else the face voxel's pore fill (0 for bedrock and rock with
/// no pores, and on a view with no water).
pub(crate) fn ground_moisture(view: &VoxelView<'_>, x: i64, y: u32, z: u32) -> f64 {
    let c = view.config;
    if z >= c.depth || y >= c.height || !view.has_pore() {
        return 0.0;
    }
    if view.water_depth_m(x, y, z) > 0.0 {
        return 1.0;
    }
    view.pore_at(x, y, z).clamp(0.0, 1.0)
}

pub(crate) fn water_within(view: &VoxelView<'_>, x: i64, y: u32, z: u32, margin_m: f64) -> bool {
    let c = view.config;
    let v = c.voxel_m;
    if view.standing_depth_m(x, y, z) > 0.0 {
        return true;
    }
    if !(margin_m > 0.0) || !(v > 0.0) {
        return false;
    }
    let k = (margin_m / v + 1e-9).floor() as i64;
    let reach2 = (margin_m / v) * (margin_m / v) + 1e-9;
    let lo = (i64::from(y) - k).max(0) as u32;
    let hi = (i64::from(y) + k).min(i64::from(c.height) - 1) as u32;
    if k == 0 || lo >= c.height.saturating_sub(1) {
        return false;
    }
    // Water on any candidate support starts one cell above it. Rule out a dry
    // column with one mask read when that entire band fits in a single word.
    // Across a word boundary or without a trusted wet set, search as usual.
    let (first, last) = (lo + 1, (hi + 1).min(c.height - 1));
    let wet_band = view.wet_solid_masks()
        .filter(|_| first / 128 == last / 128)
        .map(|(wet, _)| {
            let mask = (u128::MAX << (first % 128)) & (u128::MAX >> (127 - last % 128));
            (wet, (c.height as usize).div_ceil(128), (first / 128) as usize, mask)
        });
    // Standing water can occur only on support faces. Enumerate those with the
    // terrain's column bits instead of visiting every solid and air voxel in the sphere.
    for dz in -k..=k {
        let zz = i64::from(z) + dz;
        let Some(zz) = c.wrap().z(zz) else { continue };
        for dx in -k..=k {
            let horizontal = dx * dx + dz * dz;
            if horizontal as f64 > reach2 {
                continue;
            }
            let xx = (x + dx).rem_euclid(i64::from(c.width));
            if let Some((wet, words, word, mask)) = wet_band {
                let column = zz as usize * c.width as usize + xx as usize;
                if wet[column * words + word] & mask == 0 {
                    continue;
                }
            }
            let mut from = lo;
            while let Some(yy) = view.lowest_support_in(xx, zz as u32, from, hi) {
                let dy = i64::from(yy) - i64::from(y);
                if (horizontal + dy * dy) as f64 <= reach2 && (dx, dy, dz) != (0, 0, 0)
                    && view.standing_depth_m(xx, yy, zz as u32) > 0.0
                {
                    return true;
                }
                if yy == hi {
                    break;
                }
                from = yy + 1;
            }
        }
    }
    false
}

/// Where the segment first enters the destination column. Work on one unwrapped
/// lap, and keep the crossed coordinate exactly on its voxel plane at tangency.
fn column_entry(from: (f64, f64), to: (f64, f64), v: f64) -> (f64, f64) {
    let crossing = |a: f64, b: f64| {
        let cell = (b / v).floor();
        if (a / v).floor() == cell {
            return (0.0, a);
        }
        let plane = if b > a { cell * v } else { (cell + 1.0) * v };
        ((plane - a) / (b - a), plane)
    };
    let (tx, x) = crossing(from.0, to.0);
    let (tz, z) = crossing(from.1, to.1);
    // The later crossing enters the square. At a corner keep both planes exact.
    (if tx >= tz { x } else { from.0 + tz * (to.0 - from.0) },
     if tz >= tx { z } else { from.1 + tx * (to.1 - from.1) })
}

/// The candidate one sub-step would move the body to, as a pure query: the new
/// position, the distance actually covered and the **standing layer it would leave the
/// body on**, or `None` when the position is refused.
///
/// The centre column must carry a support face at most `up` voxels above `standing_y` or
/// `down` below it — the nearest one, ties to the higher — and that face is the standing
/// layer the body ends on. It is the *centre* column's, not a neighbour's, because
/// `site` has to stay a support face: `step::terrain` removes an animal whose site is
/// not one.
///
/// The disc's clearance is checked at the `headroom` layers ([`headroom_voxels`]) over
/// the **highest ground under the disc** — the greatest within-climb support face of any
/// column the disc actually overlaps, never below `standing_y` or the destination. A
/// disc body straddling a riser rests on the upper surface, and this is not a nicety:
/// checking the clearance at the body's own layer alone deadlocks both the ascent and
/// the descent, because the centre has to cross the column boundary while the disc still
/// overlaps the riser, and a sub-step is capped at one footprint radius. A column whose
/// only faces are outside the climb — a wall, a cliff — contributes nothing, so its
/// solid is checked and refuses exactly as before.
///
/// **A step down is also checked as the next sub-step will see it** (fix 1,
/// `design/handoffs/browser-stuck-in-crags-2026-10-01.md`): when the destination's layer
/// is below `standing_y`, the disc's ground is taken again from the landing layer —
/// [`disc_ground_layer`] from `ny`, never below `ny` — and the disc must be clear over
/// the `headroom` layers above that too ([`pose_clear`]). Otherwise a column within the
/// climb of the upper layer but out of it from the lower one counts as ground on the way
/// down and as a wall once there: the landed body could move nowhere, only turn. The
/// ledge it came down from is within the climb of the landing layer on a mutual step.
/// On a deeper descent it can obstruct the disc until the hind edge clears the ledge.
/// Only descents run this second endpoint check.
///
/// The standing water at the destination must be within the body's wade depth, **or no
/// deeper than the water at the column the sub-step starts from** (within
/// [`LEVEL_TOLERANCE_M`]): a body caught deeper
/// than it can wade may always step toward the shallows or across a pool's level floor,
/// and never deeper; it may also move about the face it stands on.
/// Water this little deeper than where a body stands is the same level: a flowing stream's
/// surface slopes by millimetres a column, and "no deeper" must not read that as deeper. A
/// tolerance, not a knob: a real step deeper is a layer (`voxel_m`) of water.
pub(crate) const LEVEL_TOLERANCE_M: f64 = 0.01;

#[allow(clippy::too_many_arguments)]
fn advance_candidate(
    view: &VoxelView<'_>,
    px: f64,
    pz: f64,
    (fx, fz): (f64, f64),
    standing_y: u32,
    step: f64,
    r: f64,
    wade_depth_m: f64,
    headroom: u32,
    step_limits: StepLimits,
    water_rule: Option<WaterRule>,
) -> Option<(f64, f64, f64, u32)> {
    let c = view.config;
    let v = c.voxel_m;
    let width_m = f64::from(c.width) * v;
    let depth_m = f64::from(c.depth) * v;
    // A centre ending exactly on a plane still belongs to the open side it
    // approached. floor already does this in the negative direction. Keep the
    // positive-direction pose in that column too, including just before wrap.
    // Contact consumes the stride normally, without a false wall slide.
    let directional = step_limits.up != step_limits.down;
    let endpoint = |start: f64, direction: f64| {
        let end = start + direction * step;
        if directional && end > start && end == (end / v).round() * v {
            end.next_down()
        } else {
            end
        }
    };
    let end_x = endpoint(px, fx);
    let end_z = endpoint(pz, fz);
    let (mut nx, mut nz) = (end_x, end_z);
    // Wrap on x, and on z for a torus; a strip's z ends clamp as walls.
    nx = nx.rem_euclid(width_m);
    if c.topology.wraps_z() {
        nz = c.wrap_m().canon(nx, nz)?.1;
    } else if nz < r {
        nz = r;
    } else if nz > depth_m - r {
        nz = depth_m - r;
    }
    let cz = (nz / v).floor();
    let cz = c.wrap().z(cz as i64)?;
    let cx = ((nx / v).floor() as i64).rem_euclid(i64::from(c.width));
    // The step rule: the centre column's support face nearest the body's own standing
    // layer, within the step. No such face is a wall or a cliff edge, and refuses.
    let ny = step_target_layer(view, cx, cz as u32, standing_y, step_limits)?;
    // The body rests on the highest ground under its disc while it straddles a riser,
    // so the clearance is checked from there: every one of the `headroom` layers over
    // it, in one pass over the columns the disc can overlap.
    let cells = disc_box(v, nx, nz, r);
    // With directional steps, change support at the lip. A second riser can be
    // reachable from the shelf but solid from the approach. Carrying the old
    // layer past the lip made the rise depend on a tick ending exactly there.
    let ground_from = if ny != standing_y && directional {
        let end = (end_x, if c.topology.wraps_z() { end_z } else { nz });
        let lip = column_entry((px, pz), end, v);
        // A point contact alone cannot establish the new support. The centre
        // must enter it, with clearance from both sides of the crossing.
        if !pose_clear(view, lip.0, lip.1, standing_y, r, headroom, step_limits)
            || !pose_clear(view, lip.0, lip.1, ny, r, headroom, step_limits)
        {
            return None;
        }
        // Keep the upper headroom check when lowering the body.
        ny.max(standing_y)
    } else {
        standing_y
    };
    // On level ground an empty band above the disc proves both that no
    // support raises it and that its head fits. The wading search tests the
    // same walk as the motor, often for many substeps on a flat lake floor.
    let level_clear = ny == standing_y && (headroom == 0 || !disc_hits_solid(
        view, cells, nx, nz, standing_y + 1, standing_y.saturating_add(step_limits.up.max(headroom)), r,
    ));
    let (clearance, hits) = if level_clear {
        (standing_y, false)
    } else {
        let clearance = disc_ground_layer(view, cells, nx, nz, r, ground_from, step_limits)
            .max(standing_y.max(ny));
        let hits = headroom > 0 && disc_hits_solid(view, cells, nx, nz, clearance + 1, clearance + headroom, r);
        (clearance, hits)
    };
    if hits || (ny < standing_y && !pose_clear(view, nx, nz, ny, r, headroom, step_limits)) {
        // EDGE-2, out of a wall: a body whose disc is already caught in solid where it
        // stands (it grew against a wall, or came down a stem or a vine beside one) may take
        // a step that leaves it no deeper in it; a clear body never enters. TRAPS: "no
        // deeper", not "less deep": along a wall it is caught in (a juvenile grown wider than
        // its ledge, a loftstrider grown against an overhang's side) a step keeps the same
        // depth, and "less deep" refused every heading but the one straight out.
        let here = pose_penetration(view, px, pz, standing_y, r, headroom, step_limits);
        if !(here > 0.0) {
            return None;
        }
        let mut there = if hits { disc_penetration(view, cells, nx, nz, clearance + 1, clearance + headroom, r) } else { 0.0 };
        if ny < standing_y {
            there = there.max(pose_penetration(view, nx, nz, ny, r, headroom, step_limits));
        }
        if !(there <= here + PENETRATION_EPS_M) {
            return None;
        }
    }
    // A water-bound body (roster R2b): another face must have standing water within its
    // margin, or the step is refused as a wall's is.
    if let Some(rule) = water_rule {
        let hz = if c.topology.wraps_z() { c.wrap().z((pz / v).floor() as i64)? } else { ((pz / v).floor().max(0.0) as u32).min(c.depth.saturating_sub(1)) };
        let hx = ((px / v).floor() as i64).rem_euclid(i64::from(c.width));
        let same_face = (hx, hz) == (cx, cz as u32) && ny == standing_y;
        if !same_face && !rule.admits(view, cx, ny, cz as u32) {
            return None;
        }
    }
    // A wade-way probe already accounts for depth in its edge cost. Its
    // infinite motor limit admits every depth, including overflow.
    if wade_depth_m != f64::INFINITY {
        let there = view.water_depth_m(cx, ny, cz as u32);
        if there > wade_depth_m {
            // The escape: within the face it stands on, or to a face shallower than it.
            let hz = if c.topology.wraps_z() { c.wrap().z((pz / v).floor() as i64)? } else { ((pz / v).floor().max(0.0) as u32).min(c.depth.saturating_sub(1)) };
            let hx = ((px / v).floor() as i64).rem_euclid(i64::from(c.width));
            let same_face = (hx, hz) == (cx, cz as u32) && ny == standing_y;
            // No deeper (roster mechanics fix 2): across a flat-bottomed pool every face is as
            // deep as the next, and "strictly shallower" held a body in place until it drowned.
            // EDGE: within `LEVEL_TOLERANCE_M`, as a stream's surface slopes by millimetres a
            // column (a seedporter stood 30 min in a stream, the face upstream 2 mm deeper).
            if !same_face && !(there <= view.water_depth_m(hx, standing_y, hz) + LEVEL_TOLERANCE_M) {
                return None;
            }
        }
    }
    // The projection of the move onto the heading, wrap-aware, so a clamp at the z
    // ends is delivered as the short move it is.
    let mut dx = nx - px;
    if dx > width_m / 2.0 {
        dx -= width_m;
    } else if dx < -width_m / 2.0 {
        dx += width_m;
    }
    let dz = if c.topology.wraps_z() { c.wrap_m().delta((px, pz), (nx, nz)).1 } else { nz - pz };
    Some((nx, nz, (dx * fx + dz * fz).max(0.0), ny))
}

/// How much deeper in solid a step along a wall it is caught in may leave a body
/// ([`advance_candidate`]), metres: a float tolerance, not a knob.
const PENETRATION_EPS_M: f64 = 1e-9;

/// How deep the disc of radius `r` at `(cx, cz)`, standing on `standing_y`, is in solid over
/// its `headroom` layers above the highest within-step ground under it ([`pose_clear`]'s
/// rows): the most by which any solid voxel's square reaches inside the disc, metres; 0 when
/// the pose is clear.
pub(crate) fn pose_penetration(view: &VoxelView<'_>, cx: f64, cz: f64, standing_y: u32, r: f64, headroom: u32, step: StepLimits) -> f64 {
    if headroom == 0 {
        return 0.0;
    }
    let cells = disc_box(view.config.voxel_m, cx, cz, r);
    let ground = disc_ground_layer(view, cells, cx, cz, r, standing_y, step).max(standing_y);
    disc_penetration(view, cells, cx, cz, ground + 1, ground + headroom, r)
}

/// [`disc_hits_solid`]'s overlap as a depth: over the voxels of layers `lo..=hi` in `cells`,
/// the most by which a solid one's square reaches inside the disc, `r` less its distance from
/// the centre, metres; 0 when none does.
fn disc_penetration(view: &VoxelView<'_>, (x0, x1, z0, z1): (i64, i64, i64, i64), cx: f64, cz: f64, lo: u32, hi: u32, r: f64) -> f64 {
    let c = view.config;
    let v = c.voxel_m;
    if lo >= c.height || lo > hi {
        return 0.0;
    }
    let mut deepest: f64 = 0.0;
    for x in x0..=x1 {
        for z in z0..=z1 {
            let Some(wz) = c.wrap().z(z) else { continue };
            if !view.solid_in(x, wz, lo, hi) { continue; }
            let qx = cx.clamp(x as f64 * v, (x as f64 + 1.0) * v);
            let qz = cz.clamp(z as f64 * v, (z as f64 + 1.0) * v);
            let d = ((cx - qx).powi(2) + (cz - qz).powi(2)).sqrt();
            if d < r {
                deepest = deepest.max(r - d);
            }
        }
    }
    deepest
}

/// A probe's readout (EDGE-2): whether the motor would take a sub-step of `step` metres
/// along `dir` from `(px, pz)` on `standing_y` for `body` ([`advance_candidate`], no water
/// rule), and whether the pose it stands in now is clear ([`pose_clear`]).
#[allow(clippy::too_many_arguments)]
pub fn motor_probe(
    view: &VoxelView<'_>,
    px: f64,
    pz: f64,
    dir: (f64, f64),
    standing_y: u32,
    step: f64,
    body: &Body,
    wade_depth_m: f64,
    step_limits: StepLimits,
) -> (bool, bool) {
    let v = view.config.voxel_m;
    let (r, headroom) = (body.footprint_radius(), body.headroom_voxels(v));
    (
        advance_candidate(view, px, pz, dir, standing_y, step, r, wade_depth_m, headroom, step_limits, None).is_some(),
        pose_clear(view, px, pz, standing_y, r, headroom, step_limits),
    )
}

/// **VH-ISLE's probe**: [`motor_walk`] for a probe outside the crate (read only).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn motor_walk_probe(
    view: &VoxelView<'_>,
    from: (f64, f64),
    to: (f64, f64),
    standing_y: u32,
    r: f64,
    wade_depth_m: f64,
    headroom: u32,
    step_limits: StepLimits,
) -> Option<u32> {
    motor_walk(view, from, to, standing_y, r, wade_depth_m, headroom, step_limits)
}

/// **DROP: the motor's own walk** of a disc of radius `r` from `(fx, fz)` on layer `standing_y`
/// straight to `(tx, tz)` (no wrap: the caller's local coordinates, `tx` may run past the
/// ring), in sub-steps of at most a quarter voxel and the radius, each one [`advance_candidate`]
/// admits (no water rule): the layer it ends on, `None` when a sub-step is refused or falls
/// short.
#[allow(clippy::too_many_arguments)]
pub(crate) fn motor_walk(
    view: &VoxelView<'_>,
    (fx, fz): (f64, f64),
    (tx, tz): (f64, f64),
    standing_y: u32,
    r: f64,
    wade_depth_m: f64,
    headroom: u32,
    step_limits: StepLimits,
) -> Option<u32> {
    let (dx, dz) = (tx - fx, tz - fz);
    let len = (dx * dx + dz * dz).sqrt();
    if !(len > 0.0) {
        return Some(standing_y);
    }
    let dir = (dx / len, dz / len);
    let v = view.config.voxel_m;
    let sub = (0.25 * v).min(r.max(1e-3));
    // SP-STUCK: prefer samples inside columns. On an equal-limit sweep the
    // old layer supplies the endpoint clearance. Sampling exactly at tangency
    // could grant that sweep an intermediate support it misses on open steps.
    // Directional steps resolve their change of support in advance_candidate.
    let on_line = |p: f64| {
        let k = p / v;
        (k - k.round()).abs() < 1e-9
    };
    let n0 = (len / sub).ceil().max(1.0) as u32;
    let n = (n0..n0 + 8)
        .find(|&n| (1..n).all(|k| {
            let t = f64::from(k) / f64::from(n);
            !on_line(fx + dx * t) && !on_line(fz + dz * t)
        }))
        .unwrap_or(n0);
    let width_m = f64::from(view.config.width) * v;
    let (mut px, mut pz, mut y) = (fx.rem_euclid(width_m), fz, standing_y);
    for _ in 0..n {
        let (nx, nz, moved, ny) = advance_candidate(view, px, pz, dir, y, len / f64::from(n), r, wade_depth_m, headroom, step_limits, None)?;
        if moved < 0.5 * len / f64::from(n) {
            return None;
        }
        (px, pz, y) = (nx, nz, ny);
    }
    Some(y)
}

/// Whether a disc of radius `r` centred at `(cx, cz)`, standing on `standing_y`, is clear
/// of solid over its `headroom` layers above the highest within-step ground under it:
/// the clearance [`advance_candidate`] asks of a sub-step that stays on its layer, asked
/// of the pose itself.
pub(crate) fn pose_clear(
    view: &VoxelView<'_>,
    cx: f64,
    cz: f64,
    standing_y: u32,
    r: f64,
    headroom: u32,
    step: StepLimits,
) -> bool {
    if headroom == 0 {
        return true;
    }
    let cells = disc_box(view.config.voxel_m, cx, cz, r);
    // With no solid above the feet through either the step band or the headroom,
    // no column can lift the ground and nothing can hit the body. This is the same
    // clearance test, without a nearest-support query for every disc column.
    if !disc_hits_solid(view, cells, cx, cz, standing_y + 1, standing_y.saturating_add(headroom.max(step.up)), r) {
        return true;
    }
    let ground = disc_ground_layer(view, cells, cx, cz, r, standing_y, step).max(standing_y);
    !disc_hits_solid(view, cells, cx, cz, ground + 1, ground + headroom, r)
}

/// Whether `body`, placed on `face` as the model places one ([`crate::Pose::at_site`]),
/// stands with its whole disc clear of solid over its headroom ([`pose_clear`]). The
/// column rule ([`has_headroom`]) checks the face's own column only.
pub fn disc_clear_on_face(view: &VoxelView<'_>, body: &Body, face: Site, step: StepLimits) -> bool {
    let pose = crate::Pose::at_site(face, view.config.voxel_m);
    pose_clear(
        view,
        pose.x,
        pose.z,
        face.y,
        body.footprint_radius(),
        body.headroom_voxels(view.config.voxel_m),
        step,
    )
}

/// The support face of column `(x, z)` a body standing on `standing_y` could put its
/// feet on: the one nearest its own layer, at most `up` above it or `down` below, ties
/// to the higher.
///
/// A column cannot hold two support faces one layer apart — a support face is a solid
/// with void over it — so ties only arise for a step of two or more, and the higher
/// face is the ground a body walking over the terrain meets first.
fn step_target_layer(
    view: &VoxelView<'_>,
    x: i64,
    z: u32,
    standing_y: u32,
    step: StepLimits,
) -> Option<u32> {
    // The column's support mask answers it whole: the nearest face at or above and the
    // nearest below, ties to the higher (`VoxelView::nearest_support`).
    view.nearest_support(x, z, standing_y, step.down, step.up)
}

/// The highest within-step support face under the disc at `(cx, cz)`: the surface a
/// disc body straddling a riser actually rests on. `standing_y` when nothing under the
/// disc is higher and reachable.
///
/// The disc's overlap test is [`disc_hits_solid`]'s, to the same strictness, so a column
/// the body merely grazes at exactly the radius does not lift it.
fn disc_ground_layer(
    view: &VoxelView<'_>,
    (x0, x1, z0, z1): (i64, i64, i64, i64),
    cx: f64,
    cz: f64,
    r: f64,
    standing_y: u32,
    step: StepLimits,
) -> u32 {
    if step.up == 0 {
        return standing_y;
    }
    let c = view.config;
    let v = c.voxel_m;
    let mut best = standing_y;
    for x in x0..=x1 {
        for z in z0..=z1 {
            let Some(wz) = c.wrap().z(z) else { continue };
            let qx = cx.clamp(x as f64 * v, (x as f64 + 1.0) * v);
            let qz = cz.clamp(z as f64 * v, (z as f64 + 1.0) * v);
            let (ddx, ddz) = (cx - qx, cz - qz);
            if ddx * ddx + ddz * ddz >= r * r {
                continue;
            }
            // `x` is wrapped by the lookup itself.
            if let Some(y) = step_target_layer(view, x, wz, standing_y, step) {
                best = best.max(y);
            }
        }
    }
    best
}

/// The columns a disc of radius `r` at `(cx, cz)` can overlap, `(x0, x1, z0, z1)`
/// inclusive, `x` unwrapped.
fn disc_box(v: f64, cx: f64, cz: f64, r: f64) -> (i64, i64, i64, i64) {
    (
        ((cx - r) / v).floor() as i64,
        ((cx + r) / v).floor() as i64,
        ((cz - r) / v).floor() as i64,
        ((cz + r) / v).floor() as i64,
    )
}

/// Whether the disc at `(cx, cz)` overlaps a solid voxel at any layer in `lo..=hi`
/// (layers past the world's top hold nothing). Strict: a grazing touch at exactly the
/// radius does not block, it contacts. `cells` is the disc's [`disc_box`].
///
/// One pass over the columns for the whole run of layers — a column's layers read as
/// one mask ([`VoxelView::solid_in`]): whether a column overlaps the disc does not depend
/// on the layer.
fn disc_hits_solid(
    view: &VoxelView<'_>,
    (x0, x1, z0, z1): (i64, i64, i64, i64),
    cx: f64,
    cz: f64,
    lo: u32,
    hi: u32,
    r: f64,
) -> bool {
    let c = view.config;
    let v = c.voxel_m;
    if lo >= c.height || lo > hi {
        return false;
    }
    for x in x0..=x1 {
        for z in z0..=z1 {
            let Some(wz) = c.wrap().z(z) else { continue };
            if !view.solid_in(x, wz, lo, hi) {
                continue;
            }
            // Nearest point of the voxel's square to the disc centre.
            let qx = cx.clamp(x as f64 * v, (x as f64 + 1.0) * v);
            let qz = cz.clamp(z as f64 * v, (z as f64 + 1.0) * v);
            let (ddx, ddz) = (cx - qx, cz - qz);
            if ddx * ddx + ddz * ddz < r * r {
                return true;
            }
        }
    }
    false
}

/// What a face a climbing lineage has run into offers ([`wall_ascent`], [`wall_descent`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// Not a wall: level ground, a step within the lineage's limits, open air with no
    /// ground under it, or the strip's end. Nothing to climb.
    Not,
    /// A wall, but the way along it is shut: an overhang or a roof over the path, or no
    /// room for the body at the far end. The body turns back.
    Blocked,
    /// A climbable face ending on this standing layer of the neighbouring column (the top
    /// of a wall, or the foot of a cliff).
    Climb(u32),
}

/// **The wall rule, going up**: a body standing on
/// `(x, y, z)` faces the column one step along `dir` (`(±1, 0)` or `(0, ±1)`).
///
/// It is a wall when that column is **solid at the body's layer** `y + 1` and its first
/// support face above `y` — the top of the wall, every layer from `y + 1` to it solid —
/// is more than `up` layers higher (a lower one is a step, not a wall). The way up is
/// shut ([`Face::Blocked`]) when anything solid stands in the body's **own column**
/// between its feet and `headroom` layers over the top (an overhang: ceilings are a later
/// package), or when the top has no `headroom` of void over it. Terrain only: a stand is
/// not a voxel and is never a face.
///
/// Column-level, so the route maps can ask it of faces as well as bodies; the live body
/// also checks its disc along the way (`step`'s attach).
pub fn wall_ascent(
    view: &VoxelView<'_>,
    x: i64,
    y: u32,
    z: u32,
    dir: (i64, i64),
    headroom: u32,
    up: u32,
) -> Face {
    let c = view.config;
    let wz = i64::from(z) + dir.1;
    let Some(wz) = c.wrap().z(wz) else { return Face::Not };
    if y + 1 >= c.height {
        return Face::Not;
    }
    let (wx, wz) = ((x + dir.0).rem_euclid(i64::from(c.width)), wz as u32);
    if !view.is_solid(wx, y + 1, wz) {
        return Face::Not;
    }
    let Some(top) = view.lowest_support_in(wx, wz, y + 1, c.height - 1) else {
        return Face::Not;
    };
    if top - y <= up {
        return Face::Not;
    }
    let ceiling = (top + headroom).min(c.height - 1);
    if (y + 1..=ceiling).any(|yy| view.is_solid(x, yy, z))
        || !has_headroom(view, wx, top, wz, headroom)
    {
        return Face::Blocked;
    }
    Face::Climb(top)
}

/// **The wall rule, going down**: a body standing on `(x, y, z)` at the edge toward the
/// column along `dir`. It is a cliff when that column is **open at the body's own
/// standing layer** `y` and its highest support face below — the foot of the cliff — is
/// more than `down` layers lower. The face is the body's own column's side, so it must be
/// **solid from the foot up to `y`** (a ledge with air under it is an overhang); the way
/// down must be open up to `headroom` layers over `y` (no roof over the lip), and the
/// foot must have `headroom` of void over it. A column with no ground under it at all is
/// not a cliff, it is a hole: [`Face::Not`], refused as before.
///
/// The exact mirror of [`wall_ascent`] from the foot, so a face that can be climbed up
/// can be climbed down and the route maps may join the two ends as one undirected edge.
pub fn wall_descent(
    view: &VoxelView<'_>,
    x: i64,
    y: u32,
    z: u32,
    dir: (i64, i64),
    headroom: u32,
    down: u32,
) -> Face {
    let c = view.config;
    let az = i64::from(z) + dir.1;
    let Some(az) = c.wrap().z(az) else { return Face::Not };
    let (ax, az) = ((x + dir.0).rem_euclid(i64::from(c.width)), az as u32);
    if view.is_solid(ax, y, az) {
        return Face::Not;
    }
    let Some(foot) = y
        .checked_sub(1)
        .and_then(|below| view.highest_support_in(ax, az, 0, below))
    else {
        return Face::Not;
    };
    if y - foot <= down {
        return Face::Not;
    }
    let ceiling = (y + headroom).min(c.height - 1);
    if !(foot + 1..=y).all(|yy| view.is_solid(x, yy, z))
        || (y + 1..=ceiling).any(|yy| view.is_solid(ax, yy, az))
        || !has_headroom(view, ax, foot, az, headroom)
    {
        return Face::Blocked;
    }
    Face::Climb(foot)
}

/// Whether the disc at `(cx, cz)` is clear of solid over every layer in `layers`: the
/// live body's own check along a face, on top of the column rule.
pub(crate) fn disc_clear(
    view: &VoxelView<'_>,
    cx: f64,
    cz: f64,
    r: f64,
    layers: std::ops::RangeInclusive<u32>,
) -> bool {
    let (lo, hi) = (*layers.start(), *layers.end());
    !disc_hits_solid(view, disc_box(view.config.voxel_m, cx, cz, r), cx, cz, lo, hi, r)
}

/// The contact and wet readings of one body, from its geometry right now. `resolved`
/// is false only when the pose cannot be mapped onto the strip at all; every channel
/// that was evaluated is a valid reading, a zero included.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ContactReading {
    pub front: f64,
    pub left: f64,
    pub right: f64,
    pub underside: f64,
    pub wet: f64,
    pub resolved: bool,
}

impl ContactReading {
    const UNRESOLVED: ContactReading = ContactReading {
        front: 0.0,
        left: 0.0,
        right: 0.0,
        underside: 0.0,
        wet: 0.0,
        resolved: false,
    };
}

/// Read the four contact receptors and the wet response from the body's actual
/// geometry. Front/left/right probe the footprint's boundary arc in their direction
/// (centre and ±45°); the underside reads the support face under the centre; wet is the
/// standing water at the foot, a valid zero when dry.
///
/// **Semantic change, 2026-09-22** (`design/handoffs/voxel-founder-step-2026-09-22.md`):
/// the arcs are probed at `standing_y + 1 + climb` (the step **up**, since package
/// mobility), not at the body layer, because a
/// solid the body could step onto is not a wall. A ledge within the lineage's climb now
/// reads as open ground; a cliff face, a taller rise and a wall read exactly as they did.
/// The receptor is still one layer and one channel — the observation vector's shape and
/// its five Contact slots are untouched — and `climb = 0` reproduces the old reading
/// exactly. A body that stands still while embedded in the riser it just stepped off is
/// the one case the receptor does not describe (see `advance_candidate`); it reads clear
/// there, which is what a body that can step away from it should read.
///
/// **SP-STUCK-2**: a probe reads solid only when its column is solid at the body's own
/// layer as well as at the step up. Under a roof the step up is the roof, and a capgnawer on
/// a ledge under an overhang, its roof two layers over its feet, read a wall ahead, left and
/// right wherever it stood, turned on the spot for hours, and never walked to the ledge's
/// edge to climb down. A roof is not a wall; one too low to pass under refuses the motor
/// instead. `climb = 0` still reproduces the old reading exactly.
pub(crate) fn contact_readings(
    view: &VoxelView<'_>,
    pose: &crate::Pose,
    standing_y: u32,
    body: &Body,
    climb: u32,
) -> ContactReading {
    let c = view.config;
    let Some((cx, cz)) = pose.column_in(c.voxel_m, c.wrap()) else {
        return ContactReading::UNRESOLVED;
    };
    if standing_y + 1 >= c.height {
        return ContactReading::UNRESOLVED;
    }
    // A probe above the world is open sky, not a wall; one past the strip's `z` edge is
    // a wall at any height (D4).
    let own = body.contact_layer(standing_y, c.voxel_m);
    let layer = own + climb;
    let r = body.footprint_radius();
    let wx = cx.rem_euclid(i64::from(c.width));
    let arc = |centre: f64| boundary_arc(view, pose, r, own, layer, centre);
    ContactReading {
        front: arc(pose.heading_rad),
        left: arc(pose.heading_rad - std::f64::consts::FRAC_PI_2),
        right: arc(pose.heading_rad + std::f64::consts::FRAC_PI_2),
        underside: f64::from(view.is_support(wx, standing_y, cz)),
        wet: f64::from(view.water_depth_m(wx, standing_y, cz) > 0.0),
        resolved: true,
    }
}

/// One boundary arc: probe at the arc's centre and ±45°, a hair beyond the footprint
/// radius so a body pressed against a wall by the sweep's snap reads the wall it is
/// standing on. A body smaller than a voxel that touches a solid covers at least one
/// probe. A probe past the strip's `z` edge is solid (D4) — the sweep's clamp holds the
/// disc exactly at the edge, so a body pressed there reads it the way it reads a wall; a
/// probe above the world is open. A probe is solid when its column is solid at `layer`
/// and at the body's own layer `own` (SP-STUCK-2: a roof over the body is not a wall).
fn boundary_arc(view: &VoxelView<'_>, pose: &crate::Pose, r: f64, own: u32, layer: u32, centre: f64) -> f64 {
    let c = view.config;
    let probe = r * (1.0 + 1e-6);
    for da in [
        0.0,
        -std::f64::consts::FRAC_PI_4,
        std::f64::consts::FRAC_PI_4,
    ] {
        let a = centre + da;
        let px = pose.x + probe * a.sin();
        let pz = pose.z + probe * a.cos();
        let z = (pz / c.voxel_m).floor();
        let Some(z) = c.wrap().z(z as i64) else { return 1.0 };
        if layer >= c.height {
            continue;
        }
        let wx = ((px / c.voxel_m).floor() as i64).rem_euclid(i64::from(c.width));
        if view.material_at(wx, layer, z as u32).is_solid() && view.material_at(wx, own, z as u32).is_solid() {
            return 1.0;
        }
    }
    0.0
}

/// The columns the mouth region covers: the footprint and its short forward reach —
/// the axis from the body's centre to the reach tip's forward extreme, and the tip's
/// lateral extent — probed at the capsule's extreme points (centre, reach tip, the
/// tip's forward and lateral extremes) **and at no more than half a voxel between
/// them**. The five extreme probes alone were enough while a body fitted in about a
/// cell; the 0.75 m browser spans more than two 0.25 m cells from centre to
/// tip, and five probes skipped the column in the middle — the one a crown beside the
/// head stands in.
pub(crate) fn mouth_columns(
    view: &VoxelView<'_>,
    pose: &crate::Pose,
    body: &Body,
) -> Vec<(i64, u32)> {
    let mut cols: Vec<(i64, u32)> = Vec::new();
    mouth_columns_each(view, pose, body, |entry| {
        if !cols.contains(&entry) {
            cols.push(entry);
        }
    });
    cols
}

/// `q.floor() as i64`, without the library call: the truncation, one lower for a
/// negative non-integer. The same value for every `q` a world coordinate can be.
#[inline]
fn floor_i64(q: f64) -> i64 {
    let t = q as i64;
    if (t as f64) > q { t - 1 } else { t }
}

/// `x.rem_euclid(width)` for an `x` within a ring's width of it, without the division.
#[inline]
pub(crate) fn wrap_x(x: i64, width: i64) -> i64 {
    if x < 0 {
        if x >= -width { x + width } else { x.rem_euclid(width) }
    } else if x >= width {
        if x < 2 * width { x - width } else { x.rem_euclid(width) }
    } else {
        x
    }
}

/// [`mouth_columns`] **with repeats**: every probe's column in probe order, for a caller
/// that deduplicates a union over many poses itself (`encounter::mouth_columns_from_face`).
/// Its first occurrences are exactly [`mouth_columns`], in the same order.
pub(crate) fn mouth_columns_each(view: &VoxelView<'_>, pose: &crate::Pose, body: &Body, mut each: impl FnMut((i64, u32))) {
    let c = view.config;
    let v = c.voxel_m;
    let r = body.footprint_radius();
    let reach = body.mouth_reach_m;
    let (fx, fz) = pose.forward();
    let (rx, rz) = (fz, -fx);
    let tip = (pose.x + (r + reach) * fx, pose.z + (r + reach) * fz);
    // Along the axis, centre to the tip's forward extreme; then across the tip, one
    // lateral extreme to the other. Each run's endpoints are the old extreme probes.
    let axis = 2.0 * r + reach;
    let axis_steps = ((axis / (0.5 * v)).ceil() as usize).max(1);
    let side_steps = ((2.0 * r / (0.5 * v)).ceil() as usize).max(1);
    let width = i64::from(c.width);
    let mut probe = |px: f64, pz: f64| {
        let z = floor_i64(pz / v);
        let Some(z) = c.wrap().z(z) else { return };
        each((wrap_x(floor_i64(px / v), width), z as u32));
    };
    for k in 0..=axis_steps {
        let d = axis * (k as f64) / (axis_steps as f64);
        probe(pose.x + d * fx, pose.z + d * fz);
    }
    for k in 0..=side_steps {
        let d = -r + 2.0 * r * (k as f64) / (side_steps as f64);
        probe(tip.0 + d * rx, tip.1 + d * rz);
    }
}

/// The stock of one ground food class at a site: what a mouth over it could take.
fn pool_stock(fv: &FloraView<'_>, site: Site, food: crate::Food) -> f64 {
    fv.ground_at(site).map_or(0.0, |g| match food {
        crate::Food::Litter => g.litter,
        crate::Food::Carrion => g.carrion,
        // Glassfilm (roster R2b): the film pool at the face above its grazing refuge
        // (TASTE): a face grazed to the refuge tastes of nothing, as `take_film` gives
        // nothing there.
        crate::Food::Film => fv.edible_film(g),
        // Neither is a ground pool; a mouth never asks this of them. Nectar (F1) is a
        // flower product, not a pool, and fruit (F3) a hanging one.
        crate::Food::CapTissue | crate::Food::Foliage | crate::Food::Nectar | crate::Food::Fruit | crate::Food::Larva => 0.0,
    })
}

/// The ground site holding the most of `food` under the mouth region, and how much, or
/// `None` when the mouth touches none of it at all. Ties go to the smallest site, so
/// the answer is a pure function of the state and never of storage order.
///
/// Since decisions §3 the shredder has two ground foods rather than one — litter and
/// carrion — and this is the one scan, asked twice.
pub(crate) fn mouth_pool_site(
    fv: &FloraView<'_>,
    cols: &[(i64, u32)],
    standing_y: u32,
    food: crate::Food,
) -> Option<(Site, f64)> {
    let mut best: Option<(Site, f64)> = None;
    let mut best_amount = 0.0;
    for &(x, z) in cols {
        let site = Site {
            x: x as u32,
            y: standing_y,
            z,
        };
        let amount = pool_stock(fv, site, food);
        if amount > best_amount
            || (amount > 0.0 && amount == best_amount && best.is_some_and(|(b, _)| site < b))
        {
            best = Some((site, amount));
            best_amount = amount;
        }
    }
    best
}

/// **REMAINS: the richest dead body a mouth reaches** ([`crate::Remains`]): one whose
/// footprint has a face at the standing face's height on a mouth column (where a mouth takes
/// a pool), holding organic matter. Its id and the organic matter it holds, the most first,
/// ties to the smaller id; `None` when the mouth reaches none. A body of lineage `left` (the
/// eater's own dead it leaves, [`FounderPhysiology::dead_left`]) is no meal for it.
pub(crate) fn mouth_remains(remains: &[crate::Remains], view: &VoxelView<'_>, cols: &[(i64, u32)], standing_y: u32, left: Option<Founder>) -> Option<(u64, f64)> {
    let width = i64::from(view.config.width);
    let mut best: Option<(u64, f64)> = None;
    for r in remains {
        if !r.edible() || r.left_by(left) || best.is_some_and(|(_, b)| r.held.organic <= b) {
            continue;
        }
        if mouth_reaches(r, width, cols, standing_y) {
            best = Some((r.id, r.held.organic));
        }
    }
    best
}

/// Whether a mouth on columns `cols` at standing face height `standing_y` reaches dead body
/// `r` ([`mouth_remains`]'s test, whatever it holds): a footprint face at that height on a
/// mouth column. `width` is the world's width (columns wrap in `x`).
pub(crate) fn mouth_reaches(r: &crate::Remains, width: i64, cols: &[(i64, u32)], standing_y: u32) -> bool {
    r.faces.iter().any(|f| f.y == standing_y && cols.iter().any(|&(x, z)| x.rem_euclid(width) == i64::from(f.x) && z == f.z))
}

/// Where one bite would come from: a ground pool at a site, the tissue of a stand rooted at
/// one, or a dead body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Meal {
    /// A withdrawal from `site`'s [`crate::Food::Litter`] or [`crate::Food::Carrion`]
    /// pool.
    Pool { site: Site, food: crate::Food },
    /// A foliage withdrawal from the stand rooted at `root` in `place` on its face, bounded
    /// to the mouth's own layer range. Its food class is the stand's own, by its species'
    /// income rule ([`crate::Food::of_stand`]): a saprotroph's cap tissue, a plant's
    /// foliage — not whose mouth took it. The place is the stand's own: a face may hold a
    /// plant, a fungus and a plant beneath the first (a woody recruit in its sward,
    /// `FaceLayer::Under`), and the bite takes the one the mouth chose.
    Stand { root: Site, place: cubarium_voxel_flora::FaceLayer, food: crate::Food },
    /// Exposed living mycelium on a mouth column, after its edible caps are cropped.
    Mycelium { root: Site },
    /// A foliage withdrawal from `species`' cover on the ground-cover field cell `cell`
    /// (GROUNDCOVER-3, Wrysk's D4): the sward under a mouth column, from its layers inside
    /// the mouth's band, above its grazing floor and after its induced defence
    /// ([`cubarium_voxel_flora::Flora::take_field_foliage`]). Always foliage: the covers
    /// are photosynthetic.
    Field { cell: Site, species: cubarium_voxel_flora::Species },
    /// REMAINS: carrion off the dead body `id` ([`crate::Remains`], [`mouth_remains`]).
    Remains { id: u64 },
}

impl Meal {
    /// The food class this bite is.
    pub(crate) fn food(self) -> crate::Food {
        match self {
            Meal::Pool { food, .. } | Meal::Stand { food, .. } => food,
            Meal::Mycelium { .. } => crate::Food::CapTissue,
            Meal::Field { .. } => crate::Food::Foliage,
            Meal::Remains { .. } => crate::Food::Carrion,
        }
    }
}

/// **A lineage's foods at one mouth, and which of them it would take** (decisions §3,
/// generalised over the diet list): for each food in `diet`, litter and carrion from the
/// ground pool at the standing face, cap tissue from a saprotroph stand and foliage from a
/// photosynthetic one whose layers the mouth band reaches.
///
/// There is no new action: `bite` still means "take what is at the mouth", so when more
/// than one food is there this picks the **richest available** — the shredder's rule,
/// stated once for every diet. Ties go in [`crate::Food::ALL`] order — litter, cap
/// tissue, carrion, foliage — so the answer is a pure function of the state.
///
/// It reports two amounts: the **stock** a bite diminishes on (a pool's whole stock at
/// the site, or the stand's stock in the layers the band reaches, not its whole cap), and
/// the **offer** the comparison is made on and the taste channel encodes — the stock, or
/// for a stand `(1 − defence) ×` its stock (audit round §4: the defence is readable). A
/// pool has no defence, so its offer is its stock.
#[cfg(test)]
pub(crate) fn mouth_meal(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    cols: &[(i64, u32)],
    standing_y: u32,
    body: &Body,
    diet: crate::Diet,
) -> Option<(Meal, f64, f64)> {
    mouth_meal_worth(fv, &[], view, cols, standing_y, body, diet, &Weigh::Stock, None)
}

/// **How a mouth weighs the foods it holds** ([`FounderPhysiology::mouth_weigh`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Weigh {
    /// Each food is worth its offer: the richest-stock rule, every lineage but one.
    Stock,
    /// Each food is worth what a bite of it builds against a full bite of the best food in
    /// the diet: `worth × offer / (stock + K)`, 0–1, with `worth` the yield ratio
    /// ([`FounderPhysiology::food_worth`]) and `K` the food's bite half-stock
    /// ([`FounderPhysiology::bite_half_stock_for`]). For a pool (offer = stock) it is
    /// `worth` times the gut's own diminishing factor `E / (E + K)`; a stand's defence
    /// scales it as it scales the offer.
    Bite { worth: [f64; crate::Food::COUNT], half: [f64; crate::Food::COUNT] },
}

impl Weigh {
    /// What a food at the mouth, `stock` of it offering `offer`, is worth under this rule.
    pub(crate) fn offer(&self, food: crate::Food, stock: f64, offer: f64) -> f64 {
        match self {
            Weigh::Stock => offer,
            Weigh::Bite { worth, half } => {
                let d = stock.max(0.0) + half[food.index()].max(0.0);
                if d > 0.0 { (worth[food.index()] * offer.max(0.0) / d).clamp(0.0, 1.0) } else { 0.0 }
            }
        }
    }
}

/// `mouth_meal` with each food's offer weighed by `weigh` ([`Weigh::offer`]): the
/// comparison and the reported offer are the weighed ones; the stock a bite diminishes on
/// is unweighed. [`Weigh::Stock`] is `mouth_meal`, the richest-stock rule. Carrion is the
/// ground's pool and the dead bodies of `remains` the mouth reaches ([`mouth_remains`]): the
/// richer of the two, the pool on a tie. A dead body of lineage `left` is no meal
/// ([`mouth_remains`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn mouth_meal_worth(
    fv: &FloraView<'_>,
    remains: &[crate::Remains],
    view: &VoxelView<'_>,
    cols: &[(i64, u32)],
    standing_y: u32,
    body: &Body,
    diet: crate::Diet,
    weigh: &Weigh,
    left: Option<Founder>,
) -> Option<(Meal, f64, f64)> {
    let mut best: Option<(Meal, f64, f64)> = None;
    for food in diet.foods() {
        let found = if food.is_pool() {
            mouth_pool_site(fv, cols, standing_y, food)
                .map(|(site, stock)| (Meal::Pool { site, food }, stock, stock))
        } else {
            mouth_foliage_offer(fv, view, cols, standing_y, body, crate::Diet::only(food))
                .map(|(root, place, stock, offer)| {
                    // A bite may finish the caps and continue into the exposed root
                    // tissue. Include that food in its diminishing-stock budget, or
                    // tiny regrown caps can prevent it ever reaching the mycelium.
                    let mycelium = if food == crate::Food::CapTissue
                        && root.y == standing_y
                        && mouth_crown_layers(standing_y, body, view.config.voxel_m).contains(&(i64::from(standing_y)+1)) {
                        fv.stand_in(root, place).filter(|s| fv.edible_foliage(s) <= stock).map_or(0.0, |s|
                            fv.config.species(s.species).mycelium_graze_fraction.clamp(0.0,1.0)*s.wood.max(0.0))
                    } else { 0.0 };
                    (Meal::Stand { root, place, food }, stock+mycelium, offer+mycelium)
                })
                .or_else(|| {
                    if food != crate::Food::CapTissue
                        || !mouth_crown_layers(standing_y, body, view.config.voxel_m).contains(&(i64::from(standing_y) + 1)) {
                        return None;
                    }
                    // Mycelium is at its root face, rather than in a crown. A mouth
                    // cannot eat the stand on another ledge just because it smells it.
                    cols.iter().filter_map(|&(x,z)| {
                        let root = Site { x: x.rem_euclid(i64::from(view.config.width)) as u32, y: standing_y, z };
                        let s = fv.fungus_at(root)?;
                        let stock = fv.edible_mycelium(s);
                        (stock > 0.0).then_some((Meal::Mycelium { root }, stock, stock))
                    }).max_by(|a,b| a.2.total_cmp(&b.2).then_with(|| {
                        let root = |m: Meal| match m { Meal::Mycelium { root } => root, _ => unreachable!() };
                        root(b.0).cmp(&root(a.0))
                    }))
                })
        };
        // The ground-cover field's sward under the mouth columns (GROUNDCOVER-3): a stand
        // the mouth reaches is weighed first, so a field cell must offer strictly more.
        let field = if food.is_pool() {
            None
        } else {
            mouth_field_offer(fv, view, cols, standing_y, body, crate::Diet::only(food))
                .map(|(cell, species, stock, offer)| (Meal::Field { cell, species }, stock, offer))
        };
        let body_meal = if food == crate::Food::Carrion {
            mouth_remains(remains, view, cols, standing_y, left).map(|(id, stock)| (Meal::Remains { id }, stock, stock))
        } else {
            None
        };
        for (meal, stock, offer) in [found, field, body_meal].into_iter().flatten() {
            let offer = weigh.offer(food, stock, offer);
            if stock > 0.0 && best.is_none_or(|(_, _, b)| offer > b) {
                best = Some((meal, stock, offer));
            }
        }
    }
    best
}

/// **The ground-cover field's offer at a mouth** (GROUNDCOVER-3, plan §3.5, Wrysk's D4;
/// reach GROUNDCOVER-PARITY): the field cells whose cover's layer discs reach a mouth column
/// of `cols` — each layer's disc around the cell's own column at the radius a stand of that
/// species and per-face size on that face has ([`field_disc_covers`], the stands' own
/// [`disc_covers`]) — and of each, the cover the `diet` accepts with the most
/// `(1 − defence) × edible` inside the mouth band over those layers
/// ([`cubarium_voxel_flora::GroundCover::offer_in_where`]). The best offer wins, ties to the
/// smaller `(cell, species)`. Returns `(cell, species, stock, offer)`: the stock a bite
/// diminishes on and what a bite would get, as [`mouth_foliage_offer`]'s are for a stand.
pub(crate) fn mouth_field_offer(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    cols: &[(i64, u32)],
    standing_y: u32,
    body: &Body,
    diet: crate::Diet,
) -> Option<(Site, cubarium_voxel_flora::Species, f64, f64)> {
    if fv.field.is_empty() {
        return None;
    }
    let layers = mouth_crown_layers(standing_y, body, view.config.voxel_m);
    let accept = |sp: cubarium_voxel_flora::Species| diet.accepts(fv.config.species(sp).trophic);
    let mut best: Option<(Site, cubarium_voxel_flora::Species, f64, f64)> = None;
    each_field_cell_near(fv, view, cols, |c| {
        // Every layer sits above the support: a cell at or over the band's top is out.
        if i64::from(c.site.y) >= *layers.end() {
            return true;
        }
        let covers = |r: f64| field_disc_covers(view, c.site, r, cols);
        let Some((species, stock, offer)) =
            cubarium_voxel_flora::GroundCover::offer_in_where(fv.config, c, &layers, accept, covers)
        else {
            return true;
        };
        let better = match best {
            None => true,
            Some((site, sp, _, o)) => offer > o || (offer == o && (c.site, species) < (site, sp)),
        };
        if better {
            best = Some((c.site, species, stock, offer));
        }
        true
    });
    best
}

/// Whether a field cell's layer disc of radius `radius_v` voxels around the cell's own column
/// covers one of the mouth columns `cols`: a stand's layer disc on that face and of that
/// radius ([`disc_covers`]), so a field cell is reached from exactly where such a stand is.
pub(crate) fn field_disc_covers(view: &VoxelView<'_>, site: Site, radius_v: f64, cols: &[(i64, u32)]) -> bool {
    let (span, r2) = (radius_v.max(0.0).floor() as i64, radius_v * radius_v);
    let (sx, sz) = (i64::from(site.x), i64::from(site.z));
    cols.iter().any(|&(cx, cz)| disc_covers_in(sx, sz, span, r2, view.config.wrap(), cx, cz))
}

/// Every field cell whose disc could reach a mouth column of `cols` — within its covers'
/// widest reach ([`cubarium_voxel_flora::reach_span`]) of one, `x` wrapped and `z` on the
/// strip — once each, by ascending `x`, until `f` returns `false`. A cell left out reaches
/// no mouth column at any size; the caller asks each the exact disc question and breaks ties
/// itself.
pub(crate) fn each_field_cell_near(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    cols: &[(i64, u32)],
    mut f: impl FnMut(&cubarium_voxel_flora::FieldCell) -> bool,
) {
    each_field_cell_near_in(fv, view.config.wrap(), cols, |c, span| {
        let (sx, sz) = (i64::from(c.site.x), i64::from(c.site.z));
        !cols.iter().any(|&(cx, cz)| within_span_in(sx, sz, span, view.config.wrap(), cx, cz)) || f(c)
    });
}

/// [`each_field_cell_near`] of the one column `(cx, cz)` of a `width × depth` strip, by
/// ascending site (one column's neighbourhood: one `z` range per `x`).
pub(crate) fn each_field_cell_near_column(
    fv: &FloraView<'_>,
    width: u32,
    depth: u32,
    cx: i64,
    cz: u32,
    mut f: impl FnMut(&cubarium_voxel_flora::FieldCell) -> bool,
) {
    let (w, d) = (i64::from(width), i64::from(depth));
    each_field_cell_near_dims(fv, width, depth, &[(cx, cz)], |c, span| {
        !within_span(i64::from(c.site.x), i64::from(c.site.z), span, w, d, cx, cz) || f(c)
    });
}

pub(crate) fn each_field_cell_near_column_in(
    fv: &FloraView<'_>,
    wrap: cubarium_voxel::Wrap,
    cx: i64,
    cz: u32,
    mut f: impl FnMut(&cubarium_voxel_flora::FieldCell) -> bool,
) {

    each_field_cell_near_in(fv, wrap, &[(cx, cz)], |c, span| {
        !within_span_in(i64::from(c.site.x), i64::from(c.site.z), span, wrap, cx, cz) || f(c)
    });
}

/// The walk under [`each_field_cell_near`], with no per-cell filter: every field cell on the
/// columns within [`cubarium_voxel_flora::field_reach_span`] of one of `cols`, by ascending
/// `x`, each with its covers' widest span, until `f` returns `false`.
pub(crate) fn each_field_cell_near_dims<'f>(
    fv: &FloraView<'f>,
    width: u32,
    depth: u32,
    cols: &[(i64, u32)],
    f: impl FnMut(&'f cubarium_voxel_flora::FieldCell, i64) -> bool,
) {
    each_field_cell_near_in(fv, cubarium_voxel::Wrap { width, depth, wrap_z: false }, cols, f)
}

pub(crate) fn each_field_cell_near_in<'f>(
    fv: &FloraView<'f>,
    wrap: cubarium_voxel::Wrap,
    cols: &[(i64, u32)],
    mut f: impl FnMut(&'f cubarium_voxel_flora::FieldCell, i64) -> bool,
) {
    if fv.field.is_empty() {
        return;
    }
    let (width, depth) = (i64::from(wrap.width), i64::from(wrap.depth));
    let mut spans = [0i64; cubarium_voxel_flora::Species::COUNT];
    for &sp in cubarium_voxel_flora::Species::ALL.iter() {
        spans[sp.index()] = cubarium_voxel_flora::reach_span(fv.config, sp);
    }
    let span = cubarium_voxel_flora::field_reach_span(fv.config);
    // The x columns in reach, and per x the z range: a mouth's columns are a small cluster.
    let mut xs: Vec<(u32, u32, u32)> = Vec::new();
    for &(cx, cz) in cols {
        if !(0..width).contains(&cx) || i64::from(cz) >= depth {
            continue;
        }
        let zs = wrap.z_span(cz, span as u32);
        let n = (2 * span + 1).min(width);
        for k in 0..n {
            let x = (cx - span.min((width - 1) / 2) + k).rem_euclid(width) as u32;
            for run in zs.runs() { if !run.is_empty() { xs.push((x, run.start, run.end - 1)); } }
        }
    }
    xs.sort_unstable();
    // Merge each x's z ranges.
    let mut merged: Vec<(u32, u32, u32)> = Vec::with_capacity(xs.len());
    for (x, z0, z1) in xs {
        match merged.last_mut() {
            Some(m) if m.0 == x && z0 <= m.2.saturating_add(1) => m.2 = m.2.max(z1),
            _ => merged.push((x, z0, z1)),
        }
    }
    #[cfg(feature = "profile")]
    let (mut walked, mut offered) = (0u64, 0u64);
    #[cfg(feature = "profile")]
    let book = |walked: u64, offered: u64| {
        use cubarium_voxel::profile::{Count, add};
        add(Count::FieldNearCalls, 1);
        add(Count::FieldNearWalked, walked);
        add(Count::FieldNearOffered, offered);
    };
    // Each range's cells from the column index (GC-FAUNA: not the whole column of `x` filtered
    // by `z`), put back in site order `(y, z)`: the order that filter handed them out in.
    let mut window: Vec<&'f cubarium_voxel_flora::FieldCell> = Vec::new();
    for &(x, z0, z1) in &merged {
        window.clear();
        window.extend(fv.field.column_window(x, z0, z1));
        window.sort_unstable_by_key(|c| c.site);
        #[cfg(feature = "profile")]
        {
            walked += window.len() as u64;
        }
        for &c in &window {
            let span_c = c.stocks.iter().map(|s| spans[s.species.index()]).max().unwrap_or(0);
            #[cfg(feature = "profile")]
            {
                offered += 1;
            }
            if !f(c, span_c) {
                #[cfg(feature = "profile")]
                book(walked, offered);
                return;
            }
        }
    }
    #[cfg(feature = "profile")]
    book(walked, offered);
}

/// A lineage's step in whole voxels: how many layers up, and how many down, one
/// sub-step may move its standing face ([`FounderPhysiology::step_limits`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepLimits {
    pub up: u32,
    pub down: u32,
}

impl StepLimits {
    /// The largest rise a body can take **both ways** between two faces: the undirected
    /// adjacency a component or an acceptance check needs is mutual reachability, and a
    /// face `d` layers above another is reachable from it and back only when `d` is
    /// within both limits.
    pub fn mutual(&self) -> u32 {
        self.up.min(self.down)
    }
}

/// A length in metres as whole voxels, **rounded down** (with a hair of tolerance for a
/// limit that is an exact multiple): a riser of `k` voxels is within a step of `m` metres
/// when `k · voxel_m <= m`. A non-finite or negative length is no step at all.
pub fn step_voxels(m: f64, voxel_m: f64) -> u32 {
    if !m.is_finite() || m <= 0.0 || !voxel_m.is_finite() || voxel_m <= 0.0 {
        return 0;
    }
    (m / voxel_m + 1e-9).floor().clamp(0.0, f64::from(u32::MAX)) as u32
}

/// Whether `headroom` whole voxels of void stand over the face `(x, y, z)`.
pub fn has_headroom(view: &VoxelView<'_>, x: i64, y: u32, z: u32, headroom: u32) -> bool {
    let c = view.config;
    (1..=headroom).all(|d| {
        let yy = y + d;
        yy < c.height && !view.is_solid(x, yy, z)
    })
}

/// The crown layers one mouth can take food from, standing on `standing_y`: the cells
/// the physical band `[0, 1.33 × body height]` over the standing surface overlaps
/// (decisions §2). [`Body::mouth_layers`], named here because this is where the live
/// mouth asks for it.
pub(crate) fn mouth_crown_layers(
    standing_y: u32,
    body: &Body,
    voxel_m: f64,
) -> std::ops::RangeInclusive<i64> {
    body.mouth_layers(standing_y, voxel_m)
}

/// The stand whose crown cells the mouth region physically touches **and whose tissue
/// this `diet` accepts**: a crown cell of `stand.site` in a mouth column, at a layer
/// inside the physical mouth band ([`Body::mouth_layers`]). The most foliage wins, ties
/// to the smallest root site. `None` when the mouth is in air — a neighbouring stand
/// whose crown does not reach the mouth is not mouth input.
///
/// Reach and permission are separate tests (audit §2), and the permission is applied
/// here rather than at the withdrawal so that a stand a mouth may not eat is not
/// offered to it as taste either: since decisions §3 a glowcap cap standing in a
/// browser's band is reachable fungal tissue and not food, and a shredder's mouth sees
/// the cap and no leaf ([`crate::Diet`]).
pub(crate) fn mouth_foliage_stand(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    cols: &[(i64, u32)],
    standing_y: u32,
    body: &Body,
    diet: crate::Diet,
) -> Option<(Site, f64)> {
    mouth_foliage_offer(fv, view, cols, standing_y, body, diet).map(|(s, _, stock, _)| (s, stock))
}

/// [`mouth_foliage_stand`]'s rule with the **offer** it chose by: among the stands the
/// mouth touches, the one with the most `(1 − defence) × reachable stock` — what a bite
/// would actually get, since the plant layer takes `(1 − defence)` of the ask. Returns the stand, its
/// reachable stock (the `E` a bite diminishes on: the defence shrinks the bite once, at
/// the withdrawal, and not again here) and its offer (what taste encodes).
pub(crate) fn mouth_foliage_offer(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    cols: &[(i64, u32)],
    standing_y: u32,
    body: &Body,
    diet: crate::Diet,
) -> Option<(Site, cubarium_voxel_flora::FaceLayer, f64, f64)> {
    let layers = mouth_crown_layers(standing_y, body, view.config.voxel_m);
    let mut best: Option<(Site, cubarium_voxel_flora::FaceLayer, f64, f64)> = None;
    let mut consider = |stand: &cubarium_voxel_flora::Stand| {
        if !(stand.foliage > 0.0 && diet.accepts(fv.config.species(stand.species).trophic)) {
            return;
        }
        let reachable = reachable_layer_stock(fv, view, stand, cols, &layers);
        if !(reachable > 0.0) {
            return;
        }
        let offer = (1.0 - stand.defence.clamp(0.0, 1.0)) * reachable;
        let better = match best {
            None => true,
            Some((site, place, _, o)) => offer > o || (offer == o && (stand.site, stand.place) < (site, place)),
        };
        if better {
            best = Some((stand.site, stand.place, reachable, offer));
        }
    };
    // The best offer wins, ties to the smallest site: a total order, so visiting only
    // the stands near the mouth picks what the scan of every stand picked.
    match stands_near_mouth(fv, view, cols) {
        Some(near) => near.iter().for_each(|&i| consider(&fv.stands[i as usize])),
        None => fv.stands.iter().for_each(&mut consider),
    }
    best
}

/// The stands whose crowns could reach any of the mouth columns `cols`, as ascending
/// indices into `fv.stands`: the flora's reach index ([`FloraView::stands_near`]) for
/// each column, merged. `None` when the view holds no current index, and the caller
/// visits every stand.
///
/// A stand left out cannot touch the mouth: the index lists every stand at every column
/// its widest layer disc boxes, and [`each_reachable_layer`] needs a layer disc to cover
/// a mouth column.
fn stands_near_mouth(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    cols: &[(i64, u32)],
) -> Option<Vec<u32>> {
    let (w, d) = (view.config.width, view.config.depth);
    let mut near: Vec<u32> = Vec::new();
    for &(cx, cz) in cols {
        near.extend(fv.stands_near(cx, cz, w, d)?);
    }
    near.sort_unstable();
    near.dedup();
    #[cfg(debug_assertions)]
    {
        // The index against the scan it replaces: every stand that touches the mouth at
        // any band is in it.
        let every = 0..=i64::from(view.config.height);
        for (i, stand) in fv.stands.iter().enumerate() {
            if !reachable_layers(fv, view, stand, cols, &every).is_empty() {
                debug_assert!(
                    near.binary_search(&(i as u32)).is_ok(),
                    "the reach index missed {:?} at {:?} for {cols:?}",
                    stand.species,
                    stand.site
                );
            }
        }
    }
    Some(near)
}

/// What a mouth over `cols` whose band selects the cell range `layers` can take from
/// **one stand**: the sum of the edible stocks ([`cubarium_voxel_flora::StandLayer::edible`],
/// above the grazing floor) of its foliage layers whose disc cell is in range and whose
/// own disc — its own radius, which is a fraction of the crown's — covers one of the
/// columns.
///
/// This is the whole of what layers changed about reach. Before, a stand was in reach
/// or it was not and the answer was its whole `foliage`; now an adult bloomcrown offers
/// a low mouth its basal rosette and keeps its crown three cells up.
pub(crate) fn reachable_layer_stock(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    stand: &cubarium_voxel_flora::Stand,
    cols: &[(i64, u32)],
    layers: &std::ops::RangeInclusive<i64>,
) -> f64 {
    let mut sum = 0.0;
    each_reachable_layer(fv, view, stand, cols, layers, |_, stock| sum += stock);
    sum
}

/// The same, **per layer**: `(index among the stand's foliage layers, stock)`, which is
/// what an observer reporting a per-layer split reads.
pub(crate) fn reachable_layers(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    stand: &cubarium_voxel_flora::Stand,
    cols: &[(i64, u32)],
    layers: &std::ops::RangeInclusive<i64>,
) -> Vec<(usize, f64)> {
    let mut out = Vec::new();
    each_reachable_layer(fv, view, stand, cols, layers, |i, stock| out.push((i, stock)));
    out
}

/// [`reachable_layers`] one layer at a time, in profile order, with no vector: the scan
/// every mouth runs over every stand on every tick.
///
/// The stand's geometry — its `crown_voxels` and its layers' disc cells and radii — is
/// read through the flora's cached crown ([`FloraView::crown_voxels`],
/// [`FloraView::layers`]), which is a fresh computation to the bit
/// (`design/handoffs/voxel-hot-path-geometry-2026-09-24.md`, item 4); only the stocks move
/// on a bite. Whether a layer's disc covers a mouth column is asked of each column
/// ([`disc_covers`]) instead of by walking the disc's cells against the column list.
fn each_reachable_layer(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    stand: &cubarium_voxel_flora::Stand,
    cols: &[(i64, u32)],
    layers: &std::ops::RangeInclusive<i64>,
    mut f: impl FnMut(usize, f64),
) {
    each_mouth_layer(fv, view, stand, cols, layers, false, |layer| f(layer.foliage_index.unwrap_or(0), layer.edible()));
}

/// **LS-BROWSE: how stripped the part of a stand a mouth reaches is.** Over the same layers
/// [`reachable_layer_stock`] reads — but counting a layer cropped to its floor too — the
/// edible foliage they hold now and what they would hold above their grazing floors were the
/// stand full (each layer's `capacity − floor`, its share of `alpha × wood`): `(edible,
/// full)`. The stand's own full, not a world or mass scale.
pub(crate) fn reachable_layer_fill(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    stand: &cubarium_voxel_flora::Stand,
    cols: &[(i64, u32)],
    layers: &std::ops::RangeInclusive<i64>,
) -> (f64, f64) {
    let (mut edible, mut full) = (0.0, 0.0);
    each_mouth_layer(fv, view, stand, cols, layers, true, |layer| {
        edible += layer.edible();
        full += (layer.capacity - layer.floor).max(0.0);
    });
    (edible, full)
}

/// The foliage layers of `stand` a mouth over `cols` reaches through the band `layers`, in
/// profile order: disc cell in range, disc over a mouth column, and — unless `bare` — edible.
fn each_mouth_layer(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    stand: &cubarium_voxel_flora::Stand,
    cols: &[(i64, u32)],
    layers: &std::ops::RangeInclusive<i64>,
    bare: bool,
    mut f: impl FnMut(&cubarium_voxel_flora::StandLayer),
) {
    // A cheap bound before the layers are read at all: every layer of a stand sits
    // between the first cell over its support face and its crown cell, so a mouth whose
    // range misses that span can skip the stand. This scan runs over every stand for
    // every mouth on every tick.
    let crown = fv.cached_crown(stand);
    let crown_voxels = match crown {
        Some(c) => c.crown_voxels(),
        None => fv.crown_voxels(stand),
    };
    let lowest = i64::from(stand.site.y) + 1;
    let highest = i64::from(stand.site.y) + i64::from(crown_voxels);
    if *layers.end() < lowest || *layers.start() > highest {
        return;
    }
    let (sx, sz) = (i64::from(stand.site.x), i64::from(stand.site.z));
    // The same bound across: no layer's disc reaches past the crown's widest span, so a
    // mouth with no column that near is skipped without reading a layer.
    if let Some(c) = crown {
        let span = c.max_disc_span();
        if !cols
            .iter()
            .any(|&(cx, cz)| within_span_in(sx, sz, span, view.config.wrap(), cx, cz))
        {
            return;
        }
    }
    let every = match crown {
        Some(c) => c.layers(fv.config, stand),
        None => cubarium_voxel_flora::layer_iter(fv.config, stand, fv.config.voxel_m),
    };
    for layer in every.filter(|l| l.kind.bears_foliage()) {
        // What a mouth could take is what stands above the grazing floor: the flora
        // layer's one reading of food.
        if !(bare || layer.edible() > 0.0) || !layers.contains(&layer.cell) {
            continue;
        }
        let span = layer.radius_v.floor() as i64;
        let r2 = layer.radius_v * layer.radius_v;
        if cols
            .iter()
            .any(|&(cx, cz)| disc_covers_in(sx, sz, span, r2, view.config.wrap(), cx, cz))
        {
            f(&layer);
        }
    }
}

/// **The cell a stand's bite comes from** (FEED-ROLLOUT round 2, the aim, [`Animal::bite`]):
/// the lowest of the stand's foliage layers the mouth reaches by [`each_reachable_layer`]'s
/// rule (edible, inside the band `layers`, its disc over a mouth column), at the mouth
/// column it covers nearest the stand's root. A read of the plant layer as it stands, for
/// the presenter only; `None` when the mouth reaches none of it.
pub(crate) fn bitten_cell(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    root: Site,
    place: cubarium_voxel_flora::FaceLayer,
    cols: &[(i64, u32)],
    layers: &std::ops::RangeInclusive<i64>,
) -> Option<Site> {
    let stand = fv.stand_in(root, place)?;
    let (sx, sz) = (i64::from(stand.site.x), i64::from(stand.site.z));
    let every = match fv.cached_crown(stand) {
        Some(c) => c.layers(fv.config, stand),
        None => cubarium_voxel_flora::layer_iter(fv.config, stand, fv.config.voxel_m),
    };
    let mut best: Option<((i64, i64), Site)> = None;
    for layer in every.filter(|l| l.kind.bears_foliage()) {
        if !(layer.edible() > 0.0) || !layers.contains(&layer.cell) || layer.cell < 0 {
            continue;
        }
        let span = layer.radius_v.floor() as i64;
        let r2 = layer.radius_v * layer.radius_v;
        for &(cx, cz) in cols {
            if !disc_covers_in(sx, sz, span, r2, view.config.wrap(), cx, cz) {
                continue;
            }
            let Some((dx, dz)) = nearest_offset_in(sx, sz, view.config.wrap(), cx, cz) else { continue };
            let key = (layer.cell, dx * dx + dz * dz);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, Site { x: cx as u32, y: layer.cell as u32, z: cz }));
            }
        }
    }
    best.map(|(_, s)| s)
}

/// Whether the integer disc of cells a layer of radius² `r2` covers around the column
/// `(sx, sz)` — every offset `(dx, dz)` within `±span` whose `dx² + dz²` is not over
/// `r2`, `x` wrapped, `z` inside the strip — holds the column `(cx, cz)`.
///
/// The disc walk it replaces asked, cell by cell, whether the mouth's column list held
/// the cell; this asks the one question per mouth column. They agree exactly: the offsets
/// that land on `cx` are `d`, `d − width`, … for `d = (cx − sx) mod width`, the nearest
/// of them to the stand has the least `dx²`, and the disc test only gets harder as `|dx|`
/// grows — so the column is covered exactly when that nearest offset is within the span
/// and passes the disc test. A column the walk could never produce (an unwrapped `x`, a
/// `z` off the strip) is covered by nothing, as before.
#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn disc_covers(sx: i64, sz: i64, span: i64, r2: f64, width: i64, depth: i64, cx: i64, cz: u32) -> bool {
    disc_covers_in(sx, sz, span, r2, cubarium_voxel::Wrap { width: width as u32, depth: depth as u32, wrap_z: false }, cx, cz)
}

pub(crate) fn disc_covers_in(sx: i64, sz: i64, span: i64, r2: f64, wrap: cubarium_voxel::Wrap, cx: i64, cz: u32) -> bool {
    let Some((dx, dz)) = nearest_offset_in(sx, sz, wrap, cx, cz) else {
        return false;
    };
    dx <= span && dz.abs() <= span && !((dx * dx + dz * dz) as f64 > r2)
}

/// Whether the column `(cx, cz)` is within `span` cells of `(sx, sz)` in wrapped `x` and
/// in `z`: the box every disc of that span lies in ([`disc_covers`] without the disc).
#[inline]
fn within_span(sx: i64, sz: i64, span: i64, width: i64, depth: i64, cx: i64, cz: u32) -> bool {
    within_span_in(sx, sz, span, cubarium_voxel::Wrap { width: width as u32, depth: depth as u32, wrap_z: false }, cx, cz)
}

fn within_span_in(sx: i64, sz: i64, span: i64, wrap: cubarium_voxel::Wrap, cx: i64, cz: u32) -> bool {
    nearest_offset_in(sx, sz, wrap, cx, cz).is_some_and(|(dx, dz)| dx <= span && dz.abs() <= span)
}

/// The offset of the column `(cx, cz)` from `(sx, sz)` with the least `|dx|` of the
/// `x` offsets that land on it, as `(|dx|, dz)`; `None` for a column no cell walk could
/// produce (an unwrapped `x`, a `z` off the strip).
#[inline]
fn nearest_offset_in(sx: i64, sz: i64, wrap: cubarium_voxel::Wrap, cx: i64, cz: u32) -> Option<(i64, i64)> {
    let (width, depth) = (i64::from(wrap.width), i64::from(wrap.depth));
    let cz = i64::from(cz);
    if cx < 0 || cx >= width || cz >= depth {
        return None;
    }
    // `(cx - sx) mod width`: both are on the strip, so one correction does it.
    let d = cx - sx;
    let d = if (0..width).contains(&d) {
        d
    } else if (-width..0).contains(&d) {
        d + width
    } else {
        d.rem_euclid(width)
    };
    Some((d.min(width - d), wrap.dz(sz, cz)))
}

/// Every foliage-bearing stand whose crown touches the actual mouth probe columns.
/// The public fauna wrapper exposes this only as a read-only autopsy diagnostic.
pub(crate) fn mouth_foliage_stands(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    cols: &[(i64, u32)],
    standing_y: u32,
    body: &Body,
    diet: crate::Diet,
) -> Vec<(Site, f64)> {
    foliage_stands_touching(
        fv,
        view,
        cols,
        &mouth_crown_layers(standing_y, body, view.config.voxel_m),
        diet,
    )
}

/// Every foliage-bearing stand whose crown **cells** sit at a layer in `layers`,
/// intersect `cols`, and whose tissue `diet` accepts.
///
/// This is [`mouth_foliage_stands`]' own scan with the layer range handed in instead of
/// derived from the manifest, because the layer range is the *only* thing that differs
/// between today's whole-voxel mouth and a metre band measured from the standing surface
/// (`design/voxel-encounter-contract-2026-09-21.md`, "Discretisation"): a crown is one
/// cell thick, so any band over the surface selects a contiguous run of layers. Nothing
/// in the live tick calls this with anything but the mouth's own range.
pub(crate) fn foliage_stands_touching(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    cols: &[(i64, u32)],
    layers: &std::ops::RangeInclusive<i64>,
    diet: crate::Diet,
) -> Vec<(Site, f64)> {
    let mut out = Vec::new();
    let mut consider = |stand: &cubarium_voxel_flora::Stand| {
        if !(stand.foliage > 0.0 && diet.accepts(fv.config.species(stand.species).trophic)) {
            return;
        }
        let reachable = reachable_layer_stock(fv, view, stand, cols, layers);
        if reachable > 0.0 {
            out.push((stand.site, reachable));
        }
    };
    // In stand order either way: the index lists ascending stand indices.
    match stands_near_mouth(fv, view, cols) {
        Some(near) => near.iter().for_each(|&i| consider(&fv.stands[i as usize])),
        None => fv.stands.iter().for_each(&mut consider),
    }
    out
}

/// A taste reading: the contact's cue response, the manifest's fixed resistance for the
/// material actually touched, and whether the mouth contacted anything at all.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TasteReading {
    pub cue: f64,
    pub resistance: f64,
    pub valid: bool,
}

impl TasteReading {
    /// Zero data, validity zero: no contact, or no channel to read.
    const INVALID: TasteReading = TasteReading {
        cue: 0.0,
        resistance: 0.0,
        valid: false,
    };
}

/// Read chemistry and resistance at the mouth's actual contact. The blind founder's
/// mouth roots at the ground: **detritus** under its mouth produces a cue response,
/// while bare ground is a valid ground contact with zero response. The diffused
/// `Chem(detritus)` field is deliberately not consulted. The browser's mouth is at body
/// height and is invalid in air.
///
/// # What decisions §3 changed here, and what it did not
///
/// The shredder now has three foods, so "what is at the mouth" is the richest of the
/// three at the mouth and not the litter alone: a shredder standing on a corpse tastes
/// the corpse. The **channel** is untouched — one cue, one resistance, one validity, at
/// the manifest's own slot — and so is the resistance mapping: all three foods are the
/// one soft class the schema calls `litter`, because the taste resistances are inside
/// the manifest digest; contract v2 left them as they were.
///
/// The browser's taste moves the other way: a glowcap cap is no longer offered to its
/// mouth at all, so it no longer tastes one.
#[cfg(test)]
pub(crate) fn taste_reading(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    pose: &crate::Pose,
    standing_y: u32,
    manifest: &Manifest,
    body: &Body,
    founder: Founder,
) -> TasteReading {
    taste_reading_at(
        fv,
        &[],
        view,
        pose,
        standing_y,
        manifest,
        body,
        FounderPhysiology::placeholder(founder).diet,
        &FounderPhysiology::placeholder(founder).mouth_weigh(),
        // The unit tests' bodies are the placeholder tables' (mass 1).
        FounderPhysiology::placeholder(founder).taste_reference_on(
            crate::CueConfig::default().emit_reference,
            view.config.voxel_m,
            fv.config,
        ),
    )
}

/// [`taste_reading`] against a reference stock `reference`
/// ([`FounderPhysiology::taste_reference_stock`]: the lineage's own `taste_reference`, else
/// `taste_reference_food`, `manifest::TASTE_REFERENCE_RULE`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn taste_reading_at(
    fv: &FloraView<'_>,
    remains: &[crate::Remains],
    view: &VoxelView<'_>,
    pose: &crate::Pose,
    standing_y: u32,
    manifest: &Manifest,
    body: &Body,
    diet: crate::Diet,
    weigh: &Weigh,
    reference: f64,
) -> TasteReading {
    let sat = manifest.tunings.chem_saturation;
    // The contact-material response: `amount / reference` cue units through the same
    // curve the field's concentration reads through. The browser's foliage cue is still
    // this — there is no foliage field to sample.
    let response = |amount: f64| {
        let c = (amount / reference).min(1.0);
        c / (c + sat)
    };
    let cols = mouth_columns(view, pose, body);
    // What is at the mouth is the lineage's own diet's richest offer ([`mouth_meal_worth`]).
    // The **channel's** class and its reading in air are the manifest's (P2 owns them):
    // the blind layout reads every food as its one soft class `litter`, and bare ground
    // as a valid zero; the lanternjaw's reads `carrion`, ground likewise; the browser's
    // reads `foliage`, and a mouth in air is no contact and no taste.
    // The taste is the brains' sense (parked): it reads every dead body as before (no lineage
    // left), so a brain's observation is unchanged by BONDS stage 1.
    let offer = mouth_meal_worth(fv, remains, view, &cols, standing_y, body, diet, weigh, None).map(|(_, _, offer)| offer);
    // The class is the manifest's taste cue; a mouth on bare ground is a valid zero for
    // every layout but the foliage-tasting ones (the browser's and the loftstrider's).
    // The capgnawer keeps the blind layout's `litter` class: its caps and litter are both
    // soft, as the shredder's three foods are.
    let class = manifest.taste_cue;
    let ground_valid = class != "foliage";
    match offer {
        Some(offer) => TasteReading {
            // A bite's worth is already a 0–1 share of a full bite of the best food: the
            // cue reads it as it is, with no stock reference (CAPGNAWER-CAPS).
            cue: match weigh {
                Weigh::Stock => response(offer),
                Weigh::Bite { .. } => offer,
            },
            resistance: resistance_of(manifest, class),
            valid: true,
        },
        None if ground_valid => TasteReading {
            cue: 0.0,
            resistance: resistance_of(manifest, "ground"),
            valid: true,
        },
        None => TasteReading::INVALID,
    }
}

/// The manifest's fixed resistance for a material class; a class the schema does not
/// map reads 0 rather than an invented number (the manifest's own tests pin the
/// classes each founder maps).
fn resistance_of(manifest: &Manifest, class: &str) -> f64 {
    manifest
        .taste_resistances
        .iter()
        .find(|(c, _)| *c == class)
        .map_or(0.0, |&(_, r)| r)
}

/// The observation vector for one founder body, built from the **pre-action state of
/// this tick**: the body's own stocks and prior-interval feedback, and the receptors'
/// geometry as it stands before anything moves or eats. Everything is clamped; a
/// non-finite input is rejected to zero rather than trained through. `senses` carries the
/// per-arena litter field and trend stores; without it (the live schedule) `Chem` reads
/// zero with validity 0. Taste remains contact-local, while `Light` and the `Cone` are
/// pure geometry. `cone_occupancy` is prepared once for all observations in a controller
/// stage so each browser does not rescan the world.
#[cfg(test)]
pub(crate) fn observation(
    fauna: &(impl crate::live::AsSee + ?Sized),
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    manifest: &Manifest,
    senses: Option<&mut crate::Senses>,
    cone_occupancy: Option<crate::senses::Occ<'_>>,
) -> Vec<f64> {
    let fauna = &fauna.see();
    let (obs, writes) = observation_read(fauna, i, view, fv, manifest, senses.as_deref(), cone_occupancy, true, true, None, None);
    if let Some(s) = senses {
        writes.apply(s, view);
    }
    obs
}

/// [`observation`] reading only: the senses handle's writes (the body's chem-trend store,
/// a light-memo miss) come back beside the vector for the caller to apply. A body's
/// observation reads nothing another body's observation writes, so a stage's
/// observations can be built side by side and their writes applied afterwards.
///
/// `tail` (contract v3): with a clock, the manifest's v3 blocks are encoded after the v2
/// layout ([`crate::observe_v3::encode`]); without one they read zero. Encoding reads only,
/// so whether it runs never changes the world.
#[allow(clippy::too_many_arguments)]
pub(crate) fn observation_read(
    fauna: &(impl crate::live::AsSee + ?Sized),
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    manifest: &Manifest,
    senses: Option<&crate::Senses>,
    cone_occupancy: Option<crate::senses::Occ<'_>>,
    full_observation: bool,
    fan: bool,
    blooms: Option<&crate::flight::Blooms>,
    tail: Option<crate::observe_v3::Clock>,
) -> (Vec<f64>, crate::senses::SenseWrites) {
    let fauna = &fauna.see();
    let (mut obs, writes) =
        observation_v2(fauna, i, view, fv, manifest, senses, cone_occupancy, full_observation, fan, blooms);
    if let Some(clock) = tail {
        crate::observe_v3::encode(fauna, i, view, fv, manifest, clock, &mut obs);
    }
    (obs, writes)
}

/// The v2 layout of [`observation_read`], in a vector of the manifest's full width (the v3
/// blocks zero).
#[allow(clippy::too_many_arguments)]
fn observation_v2(
    fauna: &(impl crate::live::AsSee + ?Sized),
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    manifest: &Manifest,
    senses: Option<&crate::Senses>,
    cone_occupancy: Option<crate::senses::Occ<'_>>,
    full_observation: bool,
    fan: bool,
    blooms: Option<&crate::flight::Blooms>,
) -> (Vec<f64>, crate::senses::SenseWrites) {
    let fauna = &fauna.see();
    let mut writes = crate::senses::SenseWrites::default();
    let a = &fauna.animals[i];
    let founder = a
        .founder
        .expect("an observation is built for a founder body");
    let phys = fauna.config.founder(founder);
    if let Some(flight) = phys.flight {
        return (flyer_observation(fauna, i, view, fv, manifest, cone_occupancy, &flight, full_observation, fan, blooms), writes);
    }
    // The body this animal actually has right now: the anchors below are fractions of
    // it, so a growing founder's eye, mouth and receptors rise with it (decisions §1).
    let body = phys.body_at(a.body);
    let mut obs = vec![0.0; manifest.inputs()];
    // Where the receptors are: the standing face, or on a wall the layer the feet have
    // reached (package mobility: "its senses read from where it is").
    let standing_y = a.sense_layer(view.config.voxel_m);

    // Self: real body state against the manifest's fixed references (times the
    // physiology's `self_reference_scale`, 1 under the contract).
    let fb = &a.founder_state.feedback;
    let k = phys.mass_scale;
    obs[0] = clamp01(a.energy / (manifest.adult_energy_reference * k));
    obs[1] = clamp01(a.reserve / (manifest.adult_reserve_reference * k));
    obs[2] = f64::from(birth_readiness(&fauna.config, a, fv));
    obs[3] = clamp01(fb.structural_loss / (manifest.structural_reference * k));
    obs[4] = clamp01(fb.intake / (manifest.body_reference * k));
    obs[5] = clamp01(fb.delivered_forward / manifest.forward_reference_m);
    obs[6] = clamp_sym(fb.delivered_turn / manifest.turn_reference_rad);
    obs[7] = if fb.attempted_equivalent > NONE_REQUESTED {
        clamp01(fb.delivered_equivalent / fb.attempted_equivalent)
    } else {
        1.0
    };

    // Contact(4), Wet and Taste: the body's geometry right now.
    let cm = module(manifest, "Contact(4)");
    let wm = module(manifest, "Wet");
    let tm = module(manifest, "Taste(1)");
    let reading = contact_readings(
        view,
        &a.pose,
        standing_y,
        &body,
        phys.step_limits(view.config.voxel_m).up,
    );
    let valid = f64::from(reading.resolved);
    obs[cm.offset] = reading.front;
    obs[cm.offset + 1] = reading.left;
    obs[cm.offset + 2] = reading.right;
    // SP-STUCK-2: on a face nothing is under the body until its climb ends. Down a cliff its
    // receptors read from the layer its feet have reached, rounded, over the column it hangs
    // in: the last half voxel above the foot read the foot's face as ground under it. Its
    // forager then took the face for a floor and a wall ahead, and turned, which on a face
    // backs it up; up again, it read the face, climbed on, and so on — capgnawer juveniles
    // hung half a voxel above a cliff's foot for hours.
    obs[cm.offset + 3] = if a.mobility.climb.is_some() { 0.0 } else { reading.underside };
    obs[cm.offset + 4] = valid;
    obs[wm.offset] = reading.wet;
    obs[wm.offset + 1] = valid;
    let taste = taste_reading_at(
        fv,
        &fauna.remains,
        view,
        &a.pose,
        standing_y,
        manifest,
        &body,
        phys.eating_diet(),
        &phys.mouth_weigh(),
        phys.taste_reference_on(fauna.config.cue.emit_reference, view.config.voxel_m, fv.config),
    );
    // A fruit taste (F3, the seedporter): the fruit in the mouth's reach — the stand it
    // climbs or perches on, else the nearest fruiting crown cell or vine face in fruit —
    // against the lineage's reference; nothing in reach is a valid zero.
    // SP-MEAL: and the larvae its mouth reaches, which its bite takes with the fruit or alone
    // ([`crate::step::glider_larva_in_reach`]): the taste is what the bite eats. It was the
    // fruit alone, so with larvae and no fruit at its mouth its forager tasted nothing and
    // walked or glided off them after a bite or two.
    let taste = if manifest.taste_cue == "fruit" {
        let reference = phys.taste_reference_on(fauna.config.cue.emit_reference, view.config.voxel_m, fv.config);
        let sat = manifest.tunings.chem_saturation;
        let fruit = crate::step::glider_fruit_in_reach(view, fv, a, phys).map(|(_, s)| s);
        let larvae = crate::step::glider_larva_in_reach(fauna, view, fv, a, phys).map(|(_, s)| s);
        let at_mouth = match (fruit, larvae) {
            (None, None) => None,
            (f, l) => Some(f.unwrap_or(0.0) + l.unwrap_or(0.0)),
        };
        match at_mouth {
            Some(stock) => {
                let c = (stock / reference).min(1.0);
                TasteReading {
                    cue: c / (c + sat),
                    resistance: resistance_of(manifest, "fruit"),
                    valid: true,
                }
            }
            // COLONIST-BODY: a hand picker with no fruit in reach tastes what its mouth
            // reaches (a carcass's carrion), as its bite then eats it.
            None if crate::step::hand_picker(phys) => taste,
            None => TasteReading {
                cue: 0.0,
                resistance: resistance_of(manifest, "ground"),
                valid: true,
            },
        }
    } else {
        taste
    };
    obs[tm.offset] = taste.cue;
    obs[tm.offset + 1] = taste.resistance;
    obs[tm.offset + 2] = f64::from(taste.valid);

    // Chem(detritus): the arena's detritus field at the receptor, response then trend
    // then validity. Blind founder only. Without a senses handle the module reads zero
    // with validity 0.
    // The capgnawer's `Chem(fungal)` (roster R1) reads the fungal field the same way, in
    // the same slot.
    // The ripple-snail's `Chem(film)` (roster R2b) reads the film field, in the same slot.
    #[derive(Clone, Copy)]
    enum ChemField {
        Detritus,
        Fungal,
        Film,
    }
    let chem = module_opt(manifest, "Chem(detritus)")
        .map(|m| (m, ChemField::Detritus))
        .or_else(|| module_opt(manifest, "Chem(fungal)").map(|m| (m, ChemField::Fungal)))
        .or_else(|| module_opt(manifest, "Chem(film)").map(|m| (m, ChemField::Film)));
    if let Some((cm, field)) = chem {
        if let Some(senses) = senses {
            let sampled = match field {
                ChemField::Detritus => senses.sample_cue(view, &a.pose, standing_y),
                ChemField::Fungal => senses.sample_fungal(view, &a.pose, standing_y),
                ChemField::Film => senses.sample_film(view, &a.pose, standing_y),
            };
            if let Some(cue) = sampled {
                let sat = manifest.tunings.chem_saturation;
                let q = cue / (cue + sat);
                obs[cm.offset] = clamp01(q);
                let (trend, smoothed) = senses.peek_chem_trend(a.id, q, manifest);
                obs[cm.offset + 1] = trend;
                writes.chem = Some((a.id, smoothed));
                obs[cm.offset + 2] = 1.0;
            }
        }
    }

    // Light: uniform sky illumination × terrain exposure. Canopy shading and emission are
    // deferred, so a glowcap is invisible. Valid when the pose resolves to a support.
    if let Some(lm) = module_opt(manifest, "Light") {
        if let Some((cx, cz)) = a.pose.column_in(view.config.voxel_m, view.config.wrap()) {
            let wx = cx.rem_euclid(i64::from(view.config.width));
            if view.is_support(wx, standing_y, cz) {
                // A static episode's senses memo the reading per face (frozen terrain).
                let sky = match senses.and_then(|s| s.peek_sky(view, wx, standing_y, cz)) {
                    Some(Some(held)) => held,
                    // Held but not computed yet: compute it, and remember it afterwards.
                    Some(None) => {
                        let v = view.sky_visibility(wx, standing_y, cz);
                        writes.sky = Some((wx, standing_y, cz, v));
                        v
                    }
                    None => view.sky_visibility(wx, standing_y, cz),
                };
                obs[lm.offset] = clamp01(sky);
                obs[lm.offset + 1] = 1.0;
            }
        }
    }

    // Cone(3, foliage/body): the fixed ray fan, a fresh reading each observation. No
    // memory, no expansion, no body identity. Crowns use this observer's feeding threshold;
    // it reads with or without a senses handle.
    if let Some(cn) = module_opt(manifest, "Cone(3, foliage/body)") {
        let occupancy = &cone_occupancy.expect("browser observations prepare cone occupancy");
        let fruit = manifest.cone_counts_fruit.then_some(fv);
        // Fruit cones judge fruit at the hit, independently of the foliage stock.
        let gate = if fruit.is_some() { 0.0 } else { fauna.config.teachers.feed_gate };
        let occupancy = crate::senses::FeedingCone::new(
            view, fv, occupancy, phys, gate, fauna.config.cue.emit_reference,
        );
        let cone = crate::senses::cone_readings_in(
            view, fruit, &occupancy, a.id, &a.pose, standing_y, manifest, &body,
        );
        let base = cn.offset;
        for (k, sec) in cone.sectors.iter().enumerate() {
            let o = base + k * 6;
            obs[o] = sec.clear;
            obs[o + 1] = sec.all_proximity;
            obs[o + 2] = sec.foliage_fraction;
            obs[o + 3] = sec.foliage_proximity;
            obs[o + 4] = sec.body_fraction;
            obs[o + 5] = sec.body_proximity;
        }
        obs[base + 18] = f64::from(cone.valid);
    }

    (obs, writes)
}

/// BELLWING-T1: the flyer observations that cast their fan, on this thread (tests only: a
/// one-thread stage observes on the caller's thread).
#[cfg(test)]
pub(crate) mod fan_casts {
    use std::cell::Cell;

    thread_local! {
        static CASTS: Cell<u64> = const { Cell::new(0) };
    }

    pub(crate) fn count() {
        CASTS.with(|c| c.set(c.get() + 1));
    }

    /// The casts since the last call.
    pub(crate) fn take() -> u64 {
        CASTS.with(|c| c.replace(0))
    }
}

/// **A flyer's observation** (F1, predation-and-flight §3.6; [`Manifest::bellwing`]'s
/// layout): `Self` as every lineage's, plus `altitude` (the base's height over the support
/// face below, over `band_max_m`) and `ceiling` (the clear height over the base to the
/// first solid or water cell in its column, over `band_max_m`, capped at 1); `Air`
/// (perched, hanging, the clear height over its whole span, the rain rate over the
/// flight's `R₀`, grounded by the weather: a downpour or its rain latch); `Taste(1)`, the nearest
/// bloom's nectar in the mouth's reach; and the downward fan, sector by sector, with
/// `bloom` beside foliage and bodies. Without a prepared occupancy (a diagnostic) it
/// builds its own window.
#[allow(clippy::too_many_arguments)]
fn flyer_observation(
    fauna: &(impl crate::live::AsSee + ?Sized),
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    manifest: &Manifest,
    cone_occupancy: Option<crate::senses::Occ<'_>>,
    flight: &crate::Flight,
    full_observation: bool,
    fan: bool,
    blooms: Option<&crate::flight::Blooms>,
) -> Vec<f64> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let phys = fauna.config.founder(a.founder.expect("a founder body"));
    let body = phys.body_at(a.body);
    let v = view.config.voxel_m;
    let mut obs = vec![0.0; manifest.inputs()];
    let shape = crate::flight::Shape::of(phys, flight, a.body);
    let tm = module(manifest, "Taste(1)");
    let reach = shape.r + body.mouth_reach_m;
    if let Some((_, stock)) =
        crate::flight::bloom_in_reach(view, fv, crate::flight::mouth_point(a, shape), reach)
    {
        let reference = phys.taste_reference_on(fauna.config.cue.emit_reference, view.config.voxel_m, fv.config);
        let c = if reference > 0.0 { (stock / reference).min(1.0) } else { 1.0 };
        let sat = manifest.tunings.chem_saturation;
        obs[tm.offset] = clamp01(c / (c + sat));
        obs[tm.offset + 1] = resistance_of(manifest, "nectar");
        obs[tm.offset + 2] = 1.0;
    }
    if !full_observation {
        return obs;
    }
    let fb = &a.founder_state.feedback;
    let k = phys.mass_scale;
    obs[0] = clamp01(a.energy / (manifest.adult_energy_reference * k));
    obs[1] = clamp01(a.reserve / (manifest.adult_reserve_reference * k));
    obs[2] = f64::from(birth_readiness(&fauna.config, a, fv));
    obs[3] = clamp01(fb.structural_loss / (manifest.structural_reference * k));
    obs[4] = clamp01(fb.intake / (manifest.body_reference * k));
    obs[5] = clamp01(fb.delivered_forward / manifest.forward_reference_m);
    obs[6] = clamp_sym(fb.delivered_turn / manifest.turn_reference_rad);
    obs[7] = if fb.attempted_equivalent > NONE_REQUESTED {
        clamp01(fb.delivered_equivalent / fb.attempted_equivalent)
    } else {
        1.0
    };
    let band = flight.band_max_m;
    if band > 0.0 {
        obs[8] = clamp01((a.pose.y_m - crate::surface_m(a.site.y, v)) / band);
        obs[9] = clamp01(crate::flight::clear_height(view, a.pose.x, a.pose.z, a.pose.y_m, band) / band);
    }

    let am = module(manifest, "Air");
    obs[am.offset] = f64::from(a.mobility.mode == crate::MobilityMode::Perched);
    obs[am.offset + 1] = f64::from(
        a.mobility.mode == crate::MobilityMode::Perched
            && a.mobility.perch.is_some_and(|p| p.kind == crate::PerchKind::Underside),
    );
    if band > 0.0 {
        obs[am.offset + 2] = clamp01(
            crate::flight::overhead_clear(view, shape, a.pose.x, a.pose.z, a.pose.y_m, band) / band,
        );
    }
    if flight.shower_rain_reference_m_per_s > 0.0 {
        let rain = f64::from(view.weather.rain_m_per_s)
            * crate::flight::sim_seconds_per_game_second(&view.config.day);
        obs[am.offset + 3] = clamp01(rain / flight.shower_rain_reference_m_per_s);
    }
    // The weather grounds it: a downpour, or its rain latch (backlog §12).
    obs[am.offset + 4] = f64::from(
        view.weather.mode == cubarium_voxel::weather::RainMode::Downpour || a.mobility.rain_grounded,
    );

    // BELLWING-T1: a perched body whose controller never reads its fan while perched
    // ([`crate::Controller::fanless_when_perched`]) casts none; the channels read zero.
    #[cfg(test)]
    if fan {
        fan_casts::count();
    }
    if fan && let Some(fm) = module_opt(manifest, "Fan(3, bloom/foliage/body)") {
        let owned;
        let occupancy = match cone_occupancy {
            Some(o) => o,
            None => {
                owned = fauna.with_view(|fw| crate::senses::cone_occupancy_window(view, fv, fw, [a.pose.x], manifest.cone_range_m));
                crate::senses::Occ::Grid(&owned)
            }
        };
        let origin = crate::flight::eye(a, &body);
        let range = manifest.cone_range_m;
        let rays = (manifest.ray_yaw_offsets_deg.len() * manifest.ray_pitch_offsets_deg.len()) as f64;
        let owned_blooms;
        let blooms = match blooms {
            Some(blooms) => blooms,
            None => {
                owned_blooms = crate::flight::Blooms::near(view, fv, origin, range);
                &owned_blooms
            }
        };
        for (si, &centre) in manifest.sector_centres_deg.iter().enumerate().take(3) {
            let (mut clear, mut hit, mut hit_prox) = (0u32, 0u32, 0.0f64);
            let mut count = [0u32; 3];
            let mut prox = [0.0f64; 3];
            for &oyaw in manifest.ray_yaw_offsets_deg {
                for &opitch in manifest.ray_pitch_offsets_deg {
                    let dir = crate::senses::ray_direction(a.pose.heading_rad, centre, oyaw, opitch);
                    match crate::flight::fan_first_hit(view, fv, blooms, &occupancy, a.id, origin, dir, range) {
                        None => clear += 1,
                        Some((d, h)) => {
                            let p = (1.0 - d / range).clamp(0.0, 1.0);
                            hit += 1;
                            hit_prox += p;
                            let class = match h {
                                crate::ConeHit::Bloom => Some(0),
                                crate::ConeHit::FoliageCrown => Some(1),
                                crate::ConeHit::Body => Some(2),
                                _ => None,
                            };
                            if let Some(c) = class {
                                count[c] += 1;
                                prox[c] += p;
                            }
                        }
                    }
                }
            }
            let o = fm.offset + si * 8;
            obs[o] = f64::from(clear) / rays;
            obs[o + 1] = if hit > 0 { hit_prox / f64::from(hit) } else { 0.0 };
            for c in 0..3 {
                obs[o + 2 + 2 * c] = f64::from(count[c]) / rays;
                obs[o + 3 + 2 * c] = if count[c] > 0 {
                    prox[c] / f64::from(count[c])
                } else {
                    0.0
                };
            }
        }
        obs[fm.offset + 24] = 1.0;
    }
    obs
}

/// **`Self.birth_readiness`** (contract v2; [`crate::manifest::BIRTH_READINESS_RULE`]):
/// whether this tick's reproduction step would act on `animal` — start a gestation or
/// lay a clutch — read off the rules the step applies, from the pre-action state.
///
/// It is 1 only when the body is **eligible** (structure at `birth_body`, reserve at
/// the offspring package plus `surplus_floor`, a package that costs something), **not in
/// its refractory**, **not already gestating**, the **surplus hold elapses this tick**
/// (the counter the step is about to advance reaches `hold_ticks`), and — for an
/// egg-layer — the face it stands on **holds litter**. Schema 1 read 1 for any body at
/// `birth_body` holding `birth_cost`, which was true through the whole hold, the whole
/// refractory and every tick of a gestation.
///
/// A gestating body's step opens the escrow on the very tick the hold elapses, so for a
/// browser this is a one-tick pulse; an egg-layer holding its surplus off litter reads 1
/// on every tick until it stands on some.
pub fn birth_readiness(
    config: &crate::FaunaConfig,
    animal: &Animal,
    flora: &FloraView<'_>,
) -> bool {
    let sc = effective_config(config, animal);
    let rule = sc.reproduction;
    let state = &animal.reproduction;
    if state.refractory_ticks > 0 || state.escrow.is_some() {
        return false;
    }
    let cost = rule.package_cost(&sc);
    let eligible =
        cost > 0.0 && animal.body >= sc.birth_body && animal.reserve >= rule.surplus_reserve(&sc);
    if !eligible || state.surplus_ticks + 1 < rule.hold_required() {
        return false;
    }
    match rule.mode {
        crate::BirthMode::Gestation => true,
        crate::BirthMode::Eggs => {
            animal.founder.is_some()
                && (rule.dormant || flora.ground_at(animal.site).is_some_and(|g| g.litter > 0.0))
        }
    }
}

/// [`module`] without the panic: `None` when this manifest has no such module.
fn module_opt(manifest: &Manifest, name: &str) -> Option<crate::manifest::Module> {
    manifest.modules.iter().find(|m| m.name == name).copied()
}

fn module(manifest: &Manifest, name: &str) -> crate::manifest::Module {
    *manifest
        .modules
        .iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("manifest has no {name} module"))
}

fn clamp01(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn clamp_sym(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// The physiology an animal actually runs: its own founder's when it carries the marker,
/// its species' placeholder otherwise.
pub fn effective_config(config: &crate::FaunaConfig, animal: &Animal) -> SpeciesConfig {
    match animal.founder {
        // COLONY: the floor follows the live colony table (`min_workers`).
        Some(founder @ Founder::Colony) => SpeciesConfig { body_min: crate::colony::body_min(config), ..config.founder(founder).core },
        Some(founder) => config.founder(founder).core,
        None => *config.species(animal.species),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Founder;
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
    use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig};

    /// A small flat world: 8 × 6 × 6 voxels at 0.25 m, soil 1..=2, so the ground is a
    /// support face at y = 2 and bodies stand in layer 3.
    fn flat_world() -> World {
        let mut world = World::empty(VoxelConfig {
            width: 8,
            height: 6,
            depth: 6,
            voxel_m: 0.25,
            ..VoxelConfig::default()
        });
        for z in 0..6 {
            for x in 0..8 {
                for y in 1..=2 {
                    world.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        world
    }

    fn site(x: u32, z: u32) -> Site {
        Site { x, y: 2, z }
    }

    fn pose_at(x_m: f64, z_m: f64, heading: f64) -> crate::Pose {
        crate::Pose {
            x: x_m,
            z: z_m,
            heading_rad: heading,
            y_m: 0.0,
        }
    }

    const H: f64 = std::f64::consts::FRAC_PI_2; // heading east (+x)

    /// One lineage's adult geometry, the body every fixture below places.
    pub(super) fn adult(founder: Founder) -> Body {
        crate::FounderPhysiology::placeholder(founder).adult_body()
    }

    /// Full cruise over one controller period (five ticks of held action) is exactly
    /// the manifest's forward reference, and the pose follows the heading it was given
    /// — including a wrap across the seam, which is an ordinary move and not a turn.
    #[test]
    fn full_cruise_moves_the_reference_distance_along_the_heading() {
        let world = flat_world();
        let view = world.view();
        let manifest = Founder::Blind.manifest();
        let body = adult(Founder::Blind);
        let mut standing = 2u32;
        let mut pose = pose_at(0.5, 0.5, H);
        let mut total = 0.0;
        for _ in 0..manifest.cadence_ticks() {
            let motion = resolve_motion(
                &view,
                &mut pose,
                &mut standing,
                &manifest,
                &body,
                0.05,
                StepLimits { up: 1, down: 1 },
                crate::LifeConfig::default().wall_friction,
                Actions {
                    forward: 1.0,
                    turn: 0.0,
                    feed: 0.0,
                },
            );
            total += motion.delivered_forward;
        }
        assert!(
            (total - manifest.forward_reference_m).abs() < 1e-12,
            "one period at full cruise = {}",
            total
        );
        assert!((pose.x - (0.5 + manifest.forward_reference_m)).abs() < 1e-12);
        // Wrap on x: starting just before the seam, the same period lands past it, one
        // forward reference on from the start less the ring's circumference.
        let ring_m = 8.0 * 0.25;
        let mut seam = pose_at(ring_m - 0.01, 0.5, H);
        for _ in 0..manifest.cadence_ticks() {
            resolve_motion(
                &view,
                &mut seam,
                &mut standing,
                &manifest,
                &body,
                0.05,
                StepLimits { up: 1, down: 1 },
                crate::LifeConfig::default().wall_friction,
                Actions {
                    forward: 1.0,
                    turn: 0.0,
                    feed: 0.0,
                },
            );
        }
        // Derived, not pinned: package L's 0.375 m shredder cruises 0.375 m/s (1 BL/s),
        // so the landing point moves with the body length.
        let landing = ring_m - 0.01 + manifest.forward_reference_m - ring_m;
        assert!(
            landing > 0.0 && (seam.x - landing).abs() < 1e-12,
            "the pose wrapped past the seam to {}, not {landing}: it turned or stopped",
            seam.x
        );
    }

    /// Turning while stopped is permitted and paid, and the yaw cap is real: one
    /// controller period's turn is exactly the turn reference.
    #[test]
    fn turning_while_stopped_moves_only_the_heading() {
        let world = flat_world();
        let view = world.view();
        let manifest = Founder::Blind.manifest();
        let body = adult(Founder::Blind);
        let mut standing = 2u32;
        let mut pose = pose_at(0.5, 0.5, 0.0);
        let mut total = 0.0;
        let mut paid = 0.0;
        for _ in 0..manifest.cadence_ticks() {
            let motion = resolve_motion(
                &view,
                &mut pose,
                &mut standing,
                &manifest,
                &body,
                0.05,
                StepLimits { up: 1, down: 1 },
                crate::LifeConfig::default().wall_friction,
                Actions {
                    forward: 0.0,
                    turn: 1.0,
                    feed: 0.0,
                },
            );
            total += motion.delivered_turn;
            paid += motion.delivered_equivalent;
        }
        assert!(
            (total - manifest.turn_reference_rad).abs() < 1e-12,
            "one period at the yaw cap = {}",
            total
        );
        assert!(
            (pose.heading_rad - manifest.turn_reference_rad).abs() < 1e-12,
            "the heading turned to {}",
            pose.heading_rad
        );
        assert_eq!(
            (pose.x, pose.z),
            (0.5, 0.5),
            "a stopped turn does not translate"
        );
        assert!(
            paid > 0.0,
            "the turn was paid in equivalent displacement: r·|yaw| over the period"
        );
    }

    /// A wall constrains the sweep: the delivered motion stops at the wall, the block
    /// is flagged, and the contact receptors report the wall on the right side.
    #[test]
    fn a_wall_constrains_motion_and_reports_on_the_contacted_side() {
        let mut world = flat_world();
        // A two-voxel wall on column x = 4, standing proud at y = 3 and y = 4 — over
        // the founder's one-voxel climb, so it is a wall and not a ledge.
        for y in 3..=4 {
            world.apply(WorldCommand::SetMaterial {
                x: 4,
                y,
                z: 3,
                material: Material::Soil,
            });
        }
        let view = world.view();
        let manifest = Founder::Blind.manifest();
        let body = adult(Founder::Blind);
        // Heading east at z row 3, close enough to the wall that the period would
        // cross into it: the disc's front 0.02 m short of the face (package L's
        // shredder is 0.125 m wide, so the old fixed 0.95 m start was already inside).
        let mut standing = 2u32;
        let mut pose = pose_at(
            4.0 * 0.25 - body.footprint_radius() - 0.02,
            3.0 * 0.25 + 0.125,
            H,
        );
        let mut blocked = false;
        let mut attempted = 0.0;
        let mut delivered = 0.0;
        for _ in 0..manifest.cadence_ticks() {
            let motion = resolve_motion(
                &view,
                &mut pose,
                &mut standing,
                &manifest,
                &body,
                0.05,
                StepLimits { up: 1, down: 1 },
                crate::LifeConfig::default().wall_friction,
                Actions {
                    forward: 1.0,
                    turn: 0.0,
                    feed: 0.0,
                },
            );
            blocked |= motion.blocked;
            attempted += motion.attempted_equivalent;
            delivered += motion.delivered_forward;
        }
        assert!(blocked, "the wall stopped the sweep within the period");
        assert!(
            delivered < attempted,
            "attempted {} against delivered {}",
            attempted,
            delivered
        );
        assert!(
            pose.x + body.footprint_radius() <= 4.0 * 0.25 + 1e-9,
            "the disc stopped at the wall's face, at x = {}",
            pose.x
        );

        // The wall is dead ahead: front contact, no side contact.
        let contacts = contact_readings(&view, &pose, 2, &body, 1);
        assert_eq!(contacts.front, 1.0);
        assert_eq!(contacts.left, 0.0);
        assert_eq!(contacts.right, 0.0);
        assert_eq!(contacts.underside, 1.0);
        assert_eq!(contacts.wet, 0.0, "dry is a valid zero");

        // Turn to face north (a −90° turn from east): the wall is now on the body's
        // right, and the contact moved with it — contact location follows the body,
        // not the world's axes.
        let mut turned = pose;
        turned.heading_rad =
            (turned.heading_rad - std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU);
        let contacts = contact_readings(&view, &turned, 2, &body, 1);
        assert_eq!(
            contacts.right, 1.0,
            "the wall the body faces is its right after a −90° turn"
        );
        assert_eq!(contacts.front, 0.0);
    }

    /// A body needs **its own height** of void over the face it stands on
    /// (`design/handoffs/voxel-body-anchors-2026-09-22.md`), not the voxels its mouth
    /// lifts through: the 0.375 m browser asks for two cells at 0.25 m and
    /// three at 0.125 m, and the 0.125 m shredder asks for one at either. A void one
    /// cell shorter is not a place to stand and not a place to walk to.
    #[test]
    fn a_slot_shorter_than_the_body_is_not_a_place_to_stand() {
        let browser = adult(Founder::Browser);
        assert_eq!(browser.headroom_voxels(0.25), 2);
        assert_eq!(browser.headroom_voxels(0.125), 3);
        assert_eq!(
            adult(Founder::Blind).headroom_voxels(0.125),
            1,
            "a ground feeder asks for the voxel it stands in"
        );

        // A 0.125 m world: ground at y = 2, then a roof over two columns — x = 4 at
        // y = 6, leaving three cells of room, and x = 5 at y = 5, leaving two.
        let mut world = World::empty(VoxelConfig {
            width: 8,
            height: 8,
            depth: 6,
            voxel_m: 0.125,
            ..VoxelConfig::default()
        });
        for z in 0..6 {
            for x in 0..8 {
                for y in 1..=2 {
                    world.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        for (x, roof) in [(4i64, 6u32), (5, 5)] {
            world.apply(WorldCommand::SetMaterial {
                x,
                y: roof,
                z: 2,
                material: Material::Soil,
            });
        }
        let view = world.view();
        let need = browser.headroom_voxels(view.config.voxel_m);
        assert_eq!(need, 3);
        assert!(
            has_headroom(&view, 4, 2, 2, need),
            "three cells under the roof is the browser's height"
        );
        assert!(
            !has_headroom(&view, 5, 2, 2, need),
            "one cell less is a slot, not a floor"
        );
        // The shredder is a third of the browser's height and the same slot is a corridor
        // for it: the clearance is the animal's, not the grid's.
        assert!(has_headroom(
            &view,
            5,
            2,
            2,
            adult(Founder::Blind).headroom_voxels(view.config.voxel_m)
        ));
    }

    /// A rise beyond the climb is a wall and a drop beyond it is a cliff edge: the
    /// founder's centre stays on its standing layer whatever the sweep asks for. The
    /// blind founder's climb is one voxel here, so the fixture is two.
    #[test]
    fn a_drop_and_a_higher_face_constrain_the_centre() {
        let mut world = flat_world();
        // A step up: column x = 5 carries two extra layers, so its support face is at
        // y = 4 — two voxels over the founder's one-voxel climb — and at y = 2 and
        // y = 3 it has no support at all.
        for y in 3..=4 {
            world.apply(WorldCommand::SetMaterial {
                x: 5,
                y,
                z: 2,
                material: Material::Soil,
            });
        }
        let view = world.view();
        let manifest = Founder::Blind.manifest();
        let body = adult(Founder::Blind);
        assert!(view.is_support(5, 4, 2));
        assert!(!view.is_support(5, 2, 2));
        assert!(!view.is_support(5, 3, 2));

        let mut pose = pose_at(5.0 * 0.25 - 0.06, 2.0 * 0.25 + 0.125, H);
        let mut blocked = false;
        let mut standing = 2u32;
        for _ in 0..manifest.cadence_ticks() {
            let motion = resolve_motion(
                &view,
                &mut pose,
                &mut standing,
                &manifest,
                &body,
                0.05,
                StepLimits { up: 1, down: 1 },
                crate::LifeConfig::default().wall_friction,
                Actions {
                    forward: 1.0,
                    turn: 0.0,
                    feed: 0.0,
                },
            );
            blocked |= motion.blocked;
        }
        assert!(blocked, "the higher face is not steppable");
        let contacts = contact_readings(&view, &pose, 2, &body, 1);
        assert_eq!(
            contacts.front, 1.0,
            "the step-up's wall is at the body layer: contact"
        );
        assert_eq!(contacts.underside, 1.0);

        // A drop: dig column x = 3 at row 4 out entirely, so there is no support face
        // within the founder's one-voxel climb — a pit the body must not walk into.
        for y in 1..=2 {
            world.apply(WorldCommand::SetMaterial {
                x: 3,
                y,
                z: 4,
                material: Material::Air,
            });
        }
        let view = world.view();
        let body = adult(Founder::Blind);
        assert!(!view.is_support(3, 2, 4));
        assert!(!view.is_support(3, 1, 4));
        let mut pose = pose_at(3.0 * 0.25 - 0.025, 4.0 * 0.25 + 0.125, H);
        let mut blocked = false;
        let mut standing = 2u32;
        for _ in 0..manifest.cadence_ticks() {
            let motion = resolve_motion(
                &view,
                &mut pose,
                &mut standing,
                &manifest,
                &body,
                0.05,
                StepLimits { up: 1, down: 1 },
                crate::LifeConfig::default().wall_friction,
                Actions {
                    forward: 1.0,
                    turn: 0.0,
                    feed: 0.0,
                },
            );
            blocked |= motion.blocked;
        }
        assert!(blocked, "the pit is not steppable either");
        let contacts = contact_readings(&view, &pose, 2, &body, 1);
        assert_eq!(
            contacts.front, 0.0,
            "a drop is open air at body level: the delivery ratio is what reports it"
        );
        assert_eq!(contacts.underside, 1.0);
    }

    /// Standing water deeper than the founder can wade stops the sweep before it.
    #[test]
    fn deep_water_stops_the_sweep() {
        let mut world = flat_world();
        // A pond on column x = 2, row 2: one voxel of free water on the face.
        let volume = 0.25 * 0.25 * 0.25;
        world.apply(WorldCommand::AddWater {
            x: 2,
            y: 3,
            z: 2,
            volume_m3: volume,
        });
        let view = world.view();
        assert!(
            view.water_depth_m(2, 2, 2) > 0.05,
            "the pond is {} deep",
            view.water_depth_m(2, 2, 2)
        );
        let manifest = Founder::Blind.manifest();
        let body = adult(Founder::Blind);
        let mut pose = pose_at(2.0 * 0.25 - 0.01, 2.0 * 0.25 + 0.125, H);
        let mut blocked = false;
        let mut standing = 2u32;
        for _ in 0..manifest.cadence_ticks() {
            let motion = resolve_motion(
                &view,
                &mut pose,
                &mut standing,
                &manifest,
                &body,
                0.05,
                StepLimits { up: 1, down: 1 },
                crate::LifeConfig::default().wall_friction,
                Actions {
                    forward: 1.0,
                    turn: 0.0,
                    feed: 0.0,
                },
            );
            blocked |= motion.blocked;
        }
        assert!(blocked);
        assert!(
            pose.x < 2.0 * 0.25,
            "the body never entered the pond column"
        );
    }

    /// A remote stock may create a local `Chem` field, but it cannot become Taste until
    /// the mouth physically reaches litter.
    #[test]
    fn blind_taste_reads_contact_stock_not_the_diffused_field() {
        let world = flat_world();
        let view = world.view();
        let mut flora = Flora::new(FloraConfig::default());
        flora.deposit(
            site(4, 2),
            Deposit {
                kind: DepositKind::Litter,
                organic: 0.2,
                mineral: 0.2 * 0.02,
                energy: 0.2 * 2.0,
            },
        );
        let mut senses = crate::Senses::new();
        let (updates, converged) = senses.settle(&view, &flora.view());
        assert!(converged, "the field settled in {updates} updates");
        let manifest = Founder::Blind.manifest();
        let body = adult(Founder::Blind);
        let pose = pose_at(2.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125, -H);
        let field = senses.sample_cue(&view, &pose, 2).expect("supported");
        assert!(
            field > 0.0,
            "the remote litter produces a local diffused cue"
        );
        let t = taste_reading(
            &flora.view(),
            &view,
            &pose,
            2,
            &manifest,
            &body,
            Founder::Blind,
        );
        assert_eq!(t.cue, 0.0, "remote litter is not mouth chemistry");
        assert!(t.valid, "bare ground is still an actual mouth contact");
        assert!((t.resistance - 0.5).abs() < 1e-12);

        flora.deposit(
            site(2, 2),
            Deposit {
                kind: DepositKind::Litter,
                organic: 0.2,
                mineral: 0.2 * 0.02,
                energy: 0.2 * 2.0,
            },
        );
        let t = taste_reading(
            &flora.view(),
            &view,
            &pose,
            2,
            &manifest,
            &body,
            Founder::Blind,
        );
        let reference = FounderPhysiology::placeholder(Founder::Blind)
            .taste_reference_stock(crate::CueConfig::default().emit_reference);
        let c = (0.2 / reference).min(1.0);
        let expected = c / (c + manifest.tunings.chem_saturation);
        assert!((t.cue - expected).abs() < 1e-12,
            "contact with litter reads its stock: {} vs {expected}", t.cue);
        assert!((t.resistance - 0.2).abs() < 1e-12, "the litter resistance");
    }

    /// Taste is a contact sensor and remains available without the remote cue field.
    #[test]
    fn blind_taste_on_bare_ground_is_valid_zero() {
        let world = flat_world();
        let view = world.view();
        let flora = Flora::new(FloraConfig::default());
        let manifest = Founder::Blind.manifest();
        let body = adult(Founder::Blind);
        let pose = pose_at(2.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125, 0.0);
        let t = taste_reading(
            &flora.view(),
            &view,
            &pose,
            2,
            &manifest,
            &body,
            Founder::Blind,
        );
        assert_eq!(t.cue, 0.0);
        assert_eq!(t.resistance, 0.5);
        assert!(t.valid);
    }

    /// The browser's mouth is at body height: a stand's crown cell in the mouth region
    /// is a valid contact, and the same stand one voxel beyond the reach is not mouth
    /// input.
    #[test]
    fn browser_taste_is_invalid_until_a_crown_reaches_the_mouth() {
        let world = flat_world();
        let view = world.view();
        let mut flora = Flora::new(FloraConfig::default());
        // A springturf on column (2, 2): its crown cell is one voxel above the face —
        // exactly the standing body's layer.
        let wood = 0.5
            * flora
                .config()
                .species(cubarium_voxel_flora::Species::Springturf)
                .wood_max;
        assert!(flora.apply(
            &world,
            cubarium_voxel_flora::Command::Seed {
                x: 2,
                z: 2,
                species: cubarium_voxel_flora::Species::Springturf,
                wood,
            },
        ));
        let fv = flora.view();
        let manifest = Founder::Browser.manifest();
        let body = adult(Founder::Browser);

        // Standing in the turf itself: contact.
        let pose = pose_at(2.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125, 0.0);
        let t = taste_reading(&fv, &view, &pose, 2, &manifest, &body, Founder::Browser);
        assert!(
            t.valid,
            "the crown cell is at the body's own column and layer"
        );
        assert!(t.cue > 0.0 && (t.resistance - 0.3).abs() < 1e-12);

        // Standing one column west facing east: the crown is within the mouth reach.
        let near = pose_at(1.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125, H);
        let t = taste_reading(&fv, &view, &near, 2, &manifest, &body, Founder::Browser);
        assert!(t.valid, "the reach reaches the neighbouring crown cell");

        // Facing away, the crown is behind the mouth: no contact, invalid.
        let mut away = near;
        away.heading_rad = (H + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU);
        let t = taste_reading(&fv, &view, &away, 2, &manifest, &body, Founder::Browser);
        assert!(
            !t.valid,
            "a stock behind the mouth is unreachable and stays unmouthed"
        );
        assert_eq!(t.cue, 0.0);
    }

    /// A controller that records what it was shown and holds rest.
    struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<Vec<f64>>>>);

    impl crate::Controller for Recorder {
        fn drive(&mut self, observation: &[f64]) -> crate::Response {
            self.0.lock().expect("log").push(observation.to_vec());
            crate::Response::Bounded(crate::Actions::REST)
        }

        fn reset(&mut self) {
            self.0.lock().expect("log").clear();
        }
    }

    /// "Initial intake/loss/motion feedback is zero", from a **depleted** start.
    ///
    /// The ticks between an introduction and the first sampling are not an interval the
    /// controller acted in, so channels 3..6 read zero and motor delivery reads 1 — even
    /// though a hungry founder has been paying upkeep out of its own structure since
    /// tick one.
    #[test]
    fn the_first_sample_reports_no_prior_interval_from_a_depleted_start() {
        for founder in [Founder::Blind, Founder::Browser] {
            let world = flat_world();
            // The minimal gut: an empty founding stomach (`s0` 0), so nothing digests
            // into the empty reserve and upkeep really comes out of structure.
            let mut config = crate::FaunaConfig::placeholder();
            config.founders[founder.index()].gut.s0 = 0.0;
            let mut fauna = Fauna::new(config);
            assert!(fauna.apply(
                &world,
                crate::Command::IntroduceFounder {
                    x: 2,
                    z: 2,
                    founder,
                    stores: crate::StartingStores::HUNGRY,
                    heading_rad: H,
                },
            ));
            let id = fauna.view().ledger.births - 1;
            let start_body = fauna.animal_by_id(id).expect("placed").body;
            let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            assert!(fauna.set_controller(id, Box::new(Recorder(log.clone()))));
            let mut flora = Flora::new(FloraConfig::default());
            let manifest = founder.manifest();
            for _ in 0..manifest.cadence_ticks() {
                fauna.step(&world, &mut flora);
            }
            let log = log.lock().expect("log");
            assert_eq!(log.len(), 1, "{founder:?}: exactly one sampling");
            let obs = &log[0];

            // The premise: with no reserve, those ticks' upkeep really did come out of
            // structure, so there was something for the old rule to leak.
            let a = *fauna.animal_by_id(id).expect("alive");
            assert_eq!(a.reserve, 0.0, "{founder:?}");
            assert!(
                a.body < start_body,
                "{founder:?}: upkeep must have eaten structure"
            );

            for c in 3..=6 {
                assert_eq!(
                    obs[c], 0.0,
                    "{founder:?}: channel {c} is not a prior interval"
                );
            }
            assert_eq!(
                obs[7], 1.0,
                "{founder:?}: nothing was requested, so delivery is 1"
            );
            // And the *stocks* are not zeroed: they are current state, and a hungry
            // founder's reserve channel says so.
            assert_eq!(obs[1], 0.0, "{founder:?}: an empty reserve reads empty");
            assert!(obs[0] > 0.0, "{founder:?}: it is still alive");
        }
    }

    /// The observation vector: real Self channels against the manifest's references,
    /// real contacts, and the sense spans left zero with validity 0.
    #[test]
    fn the_observation_is_real_body_state_with_p1c_spans_zero() {
        let mut world = flat_world();
        world.apply(WorldCommand::SetMaterial {
            x: 4,
            y: 3,
            z: 2,
            material: Material::Soil,
        });
        let mut fauna = Fauna::new(crate::FaunaConfig::placeholder());
        assert!(fauna.apply(
            &world,
            crate::Command::IntroduceFounder {
                x: 2,
                z: 2,
                founder: Founder::Blind,
                stores: crate::StartingStores::FULL,
                heading_rad: H,
            },
        ));
        let mut flora = Flora::new(FloraConfig::default());
        // Litter one column west of the body, behind it, so the settled field has a
        // gradient the cue channels can read and the mouth is not over it. (It was one
        // column east until package L: the 0.375 m shredder's mouth reaches that column.)
        flora.deposit(
            site(1, 2),
            Deposit {
                kind: DepositKind::Litter,
                organic: 0.2,
                mineral: 0.2 * 0.02,
                energy: 0.2 * 2.0,
            },
        );
        let view = world.view();
        let fv = flora.view();
        let manifest = Founder::Blind.manifest();
        let obs = observation(&fauna, 0, &view, &fv, &manifest, None, None);
        assert_eq!(obs.len(), manifest.inputs());
        assert_eq!(manifest.tail_offset(), 23, "the v2 layout");
        // Introduced at the adult reference: energy and reserve read 1. Birth readiness
        // is the step's own rule (contract v2): an adult in surplus that has held none
        // of it yet is not about to lay.
        assert!((obs[0] - 1.0).abs() < 1e-9, "energy {}", obs[0]);
        assert!((obs[1] - 1.0).abs() < 1e-9, "reserve {}", obs[1]);
        assert_eq!(obs[2], 0.0);
        // Initial feedback is zero, so no delivery was requested: motor delivery 1.
        assert_eq!(obs[3], 0.0);
        assert_eq!(obs[4], 0.0);
        assert_eq!(obs[5], 0.0);
        assert_eq!(obs[6], 0.0);
        assert_eq!(obs[7], 1.0);
        // The wall two columns east is beyond the footprint+reach: no contact.
        assert_eq!((obs[8], obs[9], obs[10]), (0.0, 0.0, 0.0));
        assert_eq!(obs[11], 1.0, "supported underside");
        assert_eq!(obs[12], 1.0, "contact validity");
        assert_eq!(obs[13], 0.0, "dry");
        assert_eq!(obs[14], 1.0, "wet validity");
        // The litter one column behind is outside the forward mouth reach: bare-ground
        // Taste is valid zero. Chem remains unavailable; Light reads the real sky.
        assert_eq!(obs[15], 0.0, "unreached litter is not taste");
        assert_eq!(obs[16], 0.5, "ground resistance");
        assert_eq!(obs[17], 1.0, "ground contact is valid");
        assert_eq!(&obs[18..21], &[0.0, 0.0, 0.0], "chem stays invalid");
        assert_eq!(obs[22], 1.0, "light validity");
        assert!(
            (0.0..=1.0).contains(&obs[21]),
            "light response is a sky fraction, got {}",
            obs[21]
        );

        // With the arena's field the blind observation also reads remote Chem. Taste
        // remains the independent contact-stock response.
        let mut senses = crate::Senses::new();
        let (updates, converged) = senses.settle(&view, &fv);
        assert!(converged, "settled in {updates}");
        let obs = observation(&fauna, 0, &view, &fv, &manifest, Some(&mut senses), None);
        assert_eq!(obs[20], 1.0, "chem validity");
        assert_eq!(obs[17], 1.0, "ground taste contact remains valid");
        assert_eq!(obs[15], 0.0, "the field does not leak into Taste");
        assert!(obs[18] > 0.0, "a cue in the field here, got {}", obs[18]);
        assert!((-1.0..=1.0).contains(&obs[19]), "trend in range");

        // The browser's observation is 37 wide and its Cone reads the real world: valid,
        // and the wall two columns east shades the front sector at the eye's layer.
        let mut browser = Fauna::new(crate::FaunaConfig::placeholder());
        assert!(browser.apply(
            &world,
            crate::Command::IntroduceFounder {
                x: 2,
                z: 2,
                founder: Founder::Browser,
                stores: crate::StartingStores::FULL,
                heading_rad: H,
            },
        ));
        let cone_occupancy = crate::senses::cone_occupancy(&view, &fv, &browser.view());
        let obs = observation(
            &browser,
            0,
            &view,
            &fv,
            &Founder::Browser.manifest(),
            None,
            Some((&cone_occupancy).into()),
        );
        assert_eq!(obs.len(), Founder::Browser.manifest().inputs());
        assert_eq!(obs[36], 1.0, "the cone reads the real world");
        assert!(
            obs[24] < 1.0,
            "the front sector is occluded by the wall, clear = {}",
            obs[24]
        );
        assert!(obs[18..36].iter().all(|v| (-1.0..=1.0).contains(v)));
    }

    /// The organ-allocation rule: total structure for a core budget is core/(1−f), the
    /// sensor share is inside that total once, and the frozen table carries the plan's
    /// 5% and 10%.
    #[test]
    fn the_organ_allocation_counts_the_sensor_share_once() {
        let blind = FounderPhysiology::placeholder(Founder::Blind);
        let browser = FounderPhysiology::placeholder(Founder::Browser);
        assert_eq!(blind.organ_structure_fraction, 0.05);
        assert_eq!(browser.organ_structure_fraction, 0.10);
        let core = 0.011875;
        let total =
            FounderPhysiology::total_structure_for_core(core, blind.organ_structure_fraction);
        assert!((total - 0.0125).abs() < 1e-12);
        assert!((blind.sensor_structure(total) - 0.05 * total).abs() < 1e-15);
        // The rule does not create matter: sensor + core is the total, not more.
        assert!((blind.sensor_structure(total) + core - total).abs() < 1e-12);
    }

    /// The mouth band is a **length**, so the same animal selects the same physical
    /// layers on either grid: the adult browser's `1.33 × 0.375 = 0.49875` m
    /// ceiling is two 0.25 m cells and four 0.125 m cells, which are the same 0.5 m of
    /// air. The shredder's `1.33 × 0.125 = 0.16625` m ceiling is the standing layer
    /// alone on the 0.25 m grid and — being over one 0.125 m cell — the standing layer
    /// and the one above it on the 0.125 m grid: a band that is not a whole number of
    /// cells selects every cell it overlaps.
    #[test]
    fn the_mouth_band_selects_the_same_physical_layers_on_both_grids() {
        let browser = adult(Founder::Browser);
        let blind = adult(Founder::Blind);
        assert!((browser.mouth_ceiling_m - 0.49875).abs() < 1e-12);
        assert_eq!(mouth_crown_layers(2, &browser, 0.25), 3..=4);
        assert_eq!(mouth_crown_layers(2, &browser, 0.125), 3..=6);
        assert_eq!(mouth_crown_layers(2, &blind, 0.25), 3..=3);
        assert_eq!(mouth_crown_layers(2, &blind, 0.125), 3..=4);
        // A touch at exactly the ceiling contributes nothing: a body whose ceiling is
        // two whole cells reaches those cells and not the one starting there.
        let mut exact = browser;
        exact.mouth_ceiling_m = 0.5;
        assert_eq!(mouth_crown_layers(2, &exact, 0.25), 3..=4);
    }

    /// The counterfactual behind the band: the **same** fixture, the same mouth columns
    /// and the same two crowns, read with a 0.49875 m mouth ceiling and again with a
    /// 0.75 m one. The crown two 0.25 m voxels above the head layer is out of the
    /// adult's physical band, and the crown at the head layer is in it either way. The
    /// band is what decides, and the manifest's `mouth_reach_up_voxels` is not read at
    /// all.
    #[test]
    fn the_band_and_not_a_voxel_count_decides_what_the_mouth_takes() {
        use cubarium_voxel_flora::{Command as FloraCommand, Species as Plant};

        let world = flat_world();
        let view = world.view();
        // The subject is the **band**, so the plants are the one-disc lollipops this
        // test was written against: what an adult bloomcrown's basal rosette does under
        // the same band is `tests/plant_layers.rs`'s claim.
        // The crowns are the test's own: a bloomcrown three 0.25 m voxels tall, whose cell
        // is the body's head layer plus two, and a springturf one voxel tall at the head.
        let mut config = FloraConfig::default().one_layer_species();
        config.bloomcrown.crown_height_m = [0.75, 0.75];
        config.springturf.crown_height_m = [0.25, 0.25];
        let mut flora = Flora::new(config);
        let bloom = flora.config().bloomcrown.wood_max;
        let turf = flora.config().springturf.wood_max;
        for (x, species, wood) in [
            (2i64, Plant::Bloomcrown, bloom),
            (5, Plant::Springturf, turf),
        ] {
            assert!(flora.apply(
                &world,
                FloraCommand::Seed {
                    x,
                    z: 2,
                    species,
                    wood,
                },
            ));
        }
        let v = flora.config().voxel_m;
        assert_eq!(flora.config().bloomcrown.crown_voxels(bloom, v), 3);
        assert_eq!(flora.config().springturf.crown_voxels(turf, v), 1);
        let fv = flora.view();
        // The band is the test's own too: an adult-browser-sized 0.49875 m ceiling.
        let mut browser = adult(Founder::Browser);
        browser.mouth_ceiling_m = 0.49875;

        let cols_over = mouth_columns(&view, &pose_at(2.5 * 0.25, 2.5 * 0.25, 0.0), &browser);
        let cols_head = mouth_columns(&view, &pose_at(5.5 * 0.25, 2.5 * 0.25, 0.0), &browser);

        assert_eq!(
            mouth_foliage_stand(&fv, &view, &cols_over, 2, &browser, crate::Diet::only(crate::Food::Foliage)),
            None,
            "a crown cell starting 0.5 m over the face is above a 0.49875 m ceiling"
        );
        assert_eq!(
            mouth_foliage_stand(&fv, &view, &cols_head, 2, &browser, crate::Diet::only(crate::Food::Foliage))
                .map(|(s, _)| s),
            Some(site(5, 2)),
            "the crown at the head layer is inside the band"
        );

        // A taller animal, same fixture: the band rises with the body and the crown
        // over the head comes into reach. Nothing else about the mouth changed.
        let mut tall = browser;
        tall.mouth_ceiling_m = 0.75;
        assert_eq!(
            mouth_foliage_stand(&fv, &view, &cols_over, 2, &tall, crate::Diet::only(crate::Food::Foliage))
                .map(|(s, _)| s),
            Some(site(2, 2)),
            "a 0.75 m band reaches the crown two voxels up"
        );
        assert_eq!(
            mouth_foliage_stand(&fv, &view, &cols_head, 2, &tall, crate::Diet::only(crate::Food::Foliage))
                .map(|(s, _)| s),
            Some(site(5, 2)),
            "and still takes the one at its feet"
        );
    }
}

#[cfg(test)]
mod step_rule_tests {
    //! The founder step rule (`design/handoffs/voxel-founder-step-2026-09-22.md`).
    //!
    //! Written from the brief before the implementation: a lineage has a climb height
    //! in metres, converted to whole voxels at the consumer, and a sub-step may move
    //! the centre column to a support face within that many layers of the body's own,
    //! up or down. Contact reports only solids the body could **not** step onto.
    //!
    //! Every case here is a handful of ticks on an 8-column fixture.

    use super::tests::adult;
    use super::*;
    use crate::manifest::Founder;
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

    /// A terraced strip: 16 × `height` × 6 at `voxel_m`, soil in `1..=base`, and the
    /// columns in `raised` carrying `rise` layers more. The support face of the low
    /// ground is `base`; of the terrace, `base + rise`.
    fn terrace(
        voxel_m: f64,
        height: u32,
        base: u32,
        raised: std::ops::Range<i64>,
        rise: u32,
    ) -> World {
        let mut world = World::empty(VoxelConfig {
            width: 16,
            height,
            depth: 6,
            voxel_m,
            ..VoxelConfig::default()
        });
        for z in 0..6 {
            for x in 0..16 {
                for y in 1..=base {
                    world.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        for z in 0..6 {
            for x in raised.clone() {
                for y in base + 1..=base + rise {
                    world.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        world
    }

    /// A pit: soil in `1..=base` everywhere, then the columns in `sunk` dug down by
    /// `drop` layers, so their support face is `base - drop`.
    fn pit(voxel_m: f64, height: u32, base: u32, sunk: std::ops::Range<i64>, drop: u32) -> World {
        let mut world = terrace(voxel_m, height, base, 0..0, 0);
        for z in 0..6 {
            for x in sunk.clone() {
                for y in base - drop + 1..=base {
                    world.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Air,
                    });
                }
            }
        }
        world
    }

    /// Walk a body east at full cruise and report where it got to: the standing layer
    /// after each tick, in order, and the final pose. `ticks` stays small.
    #[allow(clippy::too_many_arguments)]
    fn walk_east(
        world: &World,
        manifest: &Manifest,
        body: &Body,
        climb: u32,
        start_x_m: f64,
        y0: u32,
        ticks: u32,
    ) -> (crate::Pose, Vec<u32>) {
        let view = world.view();
        let v = view.config.voxel_m;
        let mut pose = crate::Pose {
            x: start_x_m,
            z: 2.5 * v,
            heading_rad: std::f64::consts::FRAC_PI_2,
            y_m: 0.0,
        };
        let mut y = y0;
        let mut layers = Vec::new();
        for _ in 0..ticks {
            resolve_motion(
                &view,
                &mut pose,
                &mut y,
                manifest,
                body,
                0.05,
                StepLimits {
                    up: climb,
                    down: climb,
                },
                crate::LifeConfig::default().wall_friction,
                Actions {
                    forward: 1.0,
                    turn: 0.0,
                    feed: 0.0,
                },
            );
            layers.push(y);
        }
        (pose, layers)
    }

    /// The conversion rounds a physical step **down**: the browser's
    /// 0.375 m both ways is 3 voxels on the 0.125 m preset and 1 on the
    /// 0.25 m presets; the shredder's 0.25 m is two voxels on the fine grid and one on
    /// the coarse one.
    #[test]
    fn level_wading_respects_both_the_depth_limit_and_overhead_rock() {
        let mut world = terrace(1.0, 8, 2, 0..0, 0);
        world.apply(WorldCommand::AddWater { x: 3, y: 3, z: 2, volume_m3: 0.75 });
        let walk = |world: &World, depth, headroom| motor_walk(
            &world.view(), (2.5, 2.5), (3.5, 2.5), 2, 0.15, depth, headroom,
            StepLimits { up: 1, down: 1 },
        );
        assert_eq!(walk(&world, 0.1, 2), None);
        assert_eq!(walk(&world, f64::INFINITY, 2), Some(2));
        world.apply(WorldCommand::SetMaterial { x: 3, y: 4, z: 2, material: Material::Bedrock });
        assert_eq!(walk(&world, f64::INFINITY, 2), None);
        assert_eq!(walk(&world, f64::INFINITY, 1), Some(2));
    }

    #[test]
    fn the_step_converts_to_whole_voxels_rounding_down() {
        let browser = crate::FounderPhysiology::placeholder(Founder::Browser);
        let shredder = crate::FounderPhysiology::placeholder(Founder::Blind);
        assert_eq!((browser.step_up_m, browser.step_down_m), (0.375, 0.375));
        assert_eq!((shredder.step_up_m, shredder.step_down_m), (0.25, 0.25));
        let l = |p: &crate::FounderPhysiology, v| {
            let s = p.step_limits(v);
            (s.up, s.down)
        };
        assert_eq!(l(&browser, 0.125), (3, 3));
        assert_eq!(l(&browser, 0.25), (1, 1));
        assert_eq!(l(&shredder, 0.125), (2, 2));
        assert_eq!(l(&shredder, 0.25), (1, 1));
    }

    /// One voxel up onto a terrace and one voxel back down off it, on the 0.25 m
    /// reference grid, for a browser whose 0.25 m climb is one voxel there. The
    /// standing layer follows the ground under the body.
    #[test]
    fn a_browser_steps_up_and_down_one_voxel_on_the_reference_grid() {
        let world = terrace(0.25, 10, 2, 5..8, 1);
        let manifest = Founder::Browser.manifest();
        let body = adult(Founder::Browser);
        let (pose, layers) = walk_east(&world, &manifest, &body, 1, 3.5 * 0.25, 2, 160);
        assert!(
            layers.contains(&3),
            "the body never got onto the terrace: {layers:?}"
        );
        assert_eq!(
            *layers.last().unwrap(),
            2,
            "and never got off it again: {layers:?}"
        );
        assert!(
            pose.x > 8.0 * 0.25,
            "the body is past the terrace at {}",
            pose.x
        );
    }

    /// The shredder's 0.25 m step is two voxels on the 0.125 m grid and one on the
    /// 0.25 m grid: a one-voxel terrace is a step on both, and a 0.5 m (two coarse
    /// voxels) terrace is a wall the sweep refuses (the founder path climbs it instead:
    /// `tests/mobility.rs`).
    #[test]
    fn a_shredder_steps_a_quarter_metre_and_meets_half_a_metre_as_a_wall() {
        let phys = crate::FounderPhysiology::placeholder(Founder::Blind);
        for (v, rise, steps) in [(0.125, 2, true), (0.25, 1, true), (0.25, 2, false)] {
            let world = terrace(v, 12, 2, 5..8, rise);
            let manifest = Founder::Blind.manifest();
            let body = adult(Founder::Blind);
            let up = phys.step_limits(v).up;
            let (_, layers) = walk_east(&world, &manifest, &body, up, 3.5 * v, 2, 60);
            assert_eq!(
                layers.contains(&(2 + rise)),
                steps,
                "a {rise}-voxel terrace at {v} m: {layers:?}"
            );
        }
    }

    /// Two voxels is over the browser's climb on the 0.25 m grid (0.5 m of rise
    /// against a 0.25 m climb) and exactly at it on the 0.125 m grid. The same animal,
    /// the same physical rise of 0.25 m, refused on one grid and taken on the other is
    /// the discretisation working, not the rule changing.
    #[test]
    fn a_two_voxel_rise_refuses_on_the_reference_grid_and_passes_on_the_fine_one() {
        let manifest = Founder::Browser.manifest();
        let body = adult(Founder::Browser);

        let coarse = terrace(0.25, 10, 2, 5..8, 2);
        let (pose, layers) = walk_east(&coarse, &manifest, &body, 1, 3.5 * 0.25, 2, 40);
        assert!(
            layers.iter().all(|&y| y == 2),
            "a 0.5 m rise is a wall for a 0.25 m climb: {layers:?}"
        );
        assert!(
            pose.x < 5.0 * 0.25,
            "the body stopped at the wall, not on it: {}",
            pose.x
        );

        let fine = terrace(0.125, 14, 4, 5..8, 2);
        let (_, layers) = walk_east(&fine, &manifest, &body, 2, 3.5 * 0.125, 4, 60);
        assert!(
            layers.contains(&6),
            "the same 0.25 m rise is two voxels of climb here: {layers:?}"
        );
    }

    /// A drop deeper than the climb is a cliff edge: the body stops on it and does not
    /// fall. A drop within the climb is a step (the terrace test's descent).
    #[test]
    fn a_drop_beyond_the_climb_refuses() {
        let manifest = Founder::Browser.manifest();
        let body = adult(Founder::Browser);
        let world = pit(0.25, 10, 4, 5..9, 2);
        let (pose, layers) = walk_east(&world, &manifest, &body, 1, 3.5 * 0.25, 4, 40);
        assert!(
            layers.iter().all(|&y| y == 4),
            "the body walked off a 0.5 m cliff: {layers:?}"
        );
        assert!(
            pose.x < 5.0 * 0.25,
            "the body should stand on the rim at {}",
            pose.x
        );

        // One voxel of the same pit is a step down.
        let shallow = pit(0.25, 10, 4, 5..9, 1);
        let (_, layers) = walk_east(&shallow, &manifest, &body, 1, 3.5 * 0.25, 4, 40);
        assert!(
            layers.contains(&3),
            "a 0.25 m drop is within the climb: {layers:?}"
        );
    }

    /// Contact is about walls, not about ground: a ledge the body could step onto
    /// reads as open, a ledge it could not reads as solid. The channel count does not
    /// change and the underside still reads the face the body is standing on.
    #[test]
    fn contact_reads_a_steppable_ledge_as_clear_and_a_taller_one_as_solid() {
        let body = adult(Founder::Browser);
        // Standing in column 4, facing east, pressed up against the terrace at x = 5.
        let pose = crate::Pose {
            x: 5.0 * 0.25 - 0.0624,
            z: 2.5 * 0.25,
            heading_rad: std::f64::consts::FRAC_PI_2,
            y_m: 0.0,
        };

        let ledge = terrace(0.25, 10, 2, 5..8, 1);
        let reading = contact_readings(&ledge.view(), &pose, 2, &body, 1);
        assert_eq!(
            reading.front, 0.0,
            "a one-voxel ledge within the climb is ground, not a wall"
        );
        assert_eq!(reading.underside, 1.0);
        assert!(reading.resolved);

        let wall = terrace(0.25, 10, 2, 5..8, 2);
        let reading = contact_readings(&wall.view(), &pose, 2, &body, 1);
        assert_eq!(
            reading.front, 1.0,
            "a two-voxel rise is over the climb: a wall, as before"
        );
        assert_eq!(reading.underside, 1.0);

        // A climb of zero is the old receptor exactly: the ledge is a wall again.
        let reading = contact_readings(&ledge.view(), &pose, 2, &body, 0);
        assert_eq!(reading.front, 1.0);
    }
}

/// **A lineage's senses** (SENSES-CORE, S1 of the senses pass; VEILHOUND-SEARCH before it):
/// what the perception core ([`crate::perception`]) senses for it. Every number is a knob
/// (`fauna.founders.<lineage>.senses.*`), set from the senses review's §1
/// (`design/7_Research/senses-review-2026-10-06.md`, which keeps Astra's ranges where it
/// agrees), the same in every preset. 0 turns a range off.
///
/// - **Sight**: a body within `sight_m` by day (`sight_night_m` below the day line), at
///   `sight_still_fraction` of that for a still body, inside `sight_half_angle_deg` of its
///   heading, on a terrain ray from its eye to the body's middle that terrain does not block.
///   3D distance.
/// - **Hearing**: a body within `hearing_m` whose received loudness — its emission
///   `speed^a × length^b` ([`crate::PerceptionConfig`]'s exponents) over the 3D distance
///   (at least `hearing_near_m`), times the occlusion factor when terrain blocks the ray —
///   is at least `hearing_min`. All around.
/// - **Tremor**: a grounded body within `tremor_m` whose footfall at it (the tremor rule,
///   `mass × speed / d²`, times the occlusion factor through terrain) is at least
///   `tremor_min`. All around.
/// - **Smell**: the scent field ([`crate::scent`]), never a body: it reads a channel's level
///   and gradient where it stands, and smells a channel at `smell_min` or above.
///   `scent` is the channel its own body lays.
///
/// **`live`** says whether its heuristics read the core's record. Off (every lineage but the
/// Veilhound in S1), its record is filled by the interim rules its reflexes ran on before the
/// senses pass ([`crate::perception::refresh`]): these values are inert until the packages
/// that give it behaviour (S2 ground responses, S3 light and flight) turn it on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SenseTable {
    /// The core fills its record (a switch, no registry row).
    pub live: bool,
    /// Sight's range by day for a moving body, metres; 0 is blind.
    pub sight_m: f64,
    /// Sight's range below the day line, metres.
    pub sight_night_m: f64,
    /// A still body is seen within this fraction of the range.
    pub sight_still_fraction: f64,
    /// Sight's half-angle from the heading, degrees (180 all around).
    pub sight_half_angle_deg: f64,
    /// Hearing's range, metres; 0 is deaf.
    pub hearing_m: f64,
    /// The faintest received loudness heard (emission / distance, m/s at the default
    /// exponents).
    pub hearing_min: f64,
    /// Tremor's range, metres; 0 feels none.
    pub tremor_m: f64,
    /// The faintest footfall felt, in the tremor's units (organic × m/s / m²).
    pub tremor_min: f64,
    /// The faintest scent level smelled, in the field's units; 0 smells nothing.
    pub smell_min: f64,
    /// The scent channel its body lays ([`crate::ScentChannel`]); `None` lays none (a switch,
    /// no registry row).
    pub scent: Option<crate::ScentChannel>,
    /// **Light** (S3, [`crate::light`]): the photoreceptor's range for a beacon, metres (3D);
    /// 0 has none.
    pub light_m: f64,
    /// The faintest beacon level it reads ([`crate::LightConfig`]'s contrast × falloff).
    pub light_min: f64,
    /// It sees the flowers' near-IR (the bellwing), not only the cyan of glowcaps and lures (a
    /// switch, no registry row).
    #[serde(alias = "uv")]
    pub nir: bool,
    /// **Cyan only up close** (FLOWER-FRUIT, Wrysk 2026-10-09): a still light of the cyan
    /// class to its eye (a glowcap; a lure to an eye without near-IR) draws it only within
    /// this, metres (3D); farther it is passed by. 0: `light_m` alone bounds it.
    pub cyan_m: f64,
    /// **Looming**: a moving body (any but its own lineage) within this, metres (3D), is a
    /// shadow falling on it; 0 reads none.
    pub loom_m: f64,
    /// **Head down** (S2): while it crops between scan pauses ([`crate::Vigil::head_down`])
    /// sight reaches this fraction of its range: the blind window. 1 is no change.
    pub feeding_sight_fraction: f64,
    /// At most this many of its own lineage are weighed per remote sensing, nearest first
    /// (S2: a herd hears its neighbours bolt). 1.
    pub kin_tracks: u32,
    /// **Kin kept for its bonds** (BONDS stage 1): of its `kin_tracks`, this share (rounded
    /// up) goes first to the bodies in range it holds the strongest bonds to, its dependent
    /// young first, so strangers met do not crowd its packmates out; the rest go nearest
    /// first. A lineage with no social table weighs them all nearest first. 0.
    pub kin_bonded_share: f64,
    /// **Still, it senses farther** (RHYTHMS-CADENCE, [`crate::rhythm`]): while the body itself
    /// has been still for `still_settle_s`, its sight and hearing and tremor ranges are this ×
    /// theirs and its hearing and tremor floors this ÷ theirs (saltatory search: a pause to look
    /// and listen detects more; a moving body's own footfall masks what it hears and feels).
    /// 1 is no change.
    pub still_gain: f64,
    /// Seconds the body has been still before [`SenseTable::still_gain`] applies.
    pub still_settle_s: f64,
}

impl Default for SenseTable {
    /// Senseless: every range off, read by no one.
    fn default() -> SenseTable {
        SenseTable {
            live: false,
            sight_m: 0.0,
            sight_night_m: 0.0,
            sight_still_fraction: 1.0,
            sight_half_angle_deg: 90.0,
            hearing_m: 0.0,
            hearing_min: 0.0,
            tremor_m: 0.0,
            tremor_min: 0.0,
            smell_min: 0.0,
            scent: None,
            light_m: 0.0,
            light_min: 0.0,
            nir: false,
            cyan_m: 0.0,
            loom_m: 0.0,
            feeding_sight_fraction: 1.0,
            kin_tracks: 1,
            kin_bonded_share: 0.0,
            still_gain: 1.0,
            still_settle_s: 0.0,
        }
    }
}

impl SenseTable {
    /// The longest of its pairwise ranges at this light, metres.
    pub fn reach_m(&self, day: bool) -> f64 {
        self.sight_range_m(day).max(self.hearing_m).max(self.tremor_m)
    }

    /// This table in light rest (CALLS-REST, [`crate::sleep`]): its ranges at `share`.
    pub fn resting(&self, share: f64) -> SenseTable {
        let s = if share.is_finite() { share.max(0.0) } else { 1.0 };
        SenseTable {
            sight_m: self.sight_m * s,
            sight_night_m: self.sight_night_m * s,
            hearing_m: self.hearing_m * s,
            tremor_m: self.tremor_m * s,
            ..*self
        }
    }

    /// This table as a body that has been still for `still_ticks` senses
    /// ([`SenseTable::still_gain`]): itself while it moves or the gain is at most 1.
    pub fn sensing(&self, still_ticks: u64) -> SenseTable {
        let g = self.still_gain;
        if !(g.is_finite() && g > 1.0) {
            return *self;
        }
        let settle = if self.still_settle_s > 0.0 { cubarium_voxel::ticks_at_least_one(self.still_settle_s) } else { 1 };
        if still_ticks < settle {
            return *self;
        }
        SenseTable {
            sight_m: self.sight_m * g,
            sight_night_m: self.sight_night_m * g,
            hearing_m: self.hearing_m * g,
            hearing_min: self.hearing_min / g,
            tremor_m: self.tremor_m * g,
            tremor_min: self.tremor_min / g,
            ..*self
        }
    }

    /// Sight's range for a moving body at this light, metres.
    pub fn sight_range_m(&self, day: bool) -> f64 {
        if day { self.sight_m } else { self.sight_night_m }
    }
}

/// **Each lineage's senses** ([`SenseTable`]), from the senses review's §1 and Astra's per-species
/// values (`design/7_Research/astra-senses-2026-10-06.md`), at the terrarium's scale (a 32 m ring,
/// 6 m deep, 16 m tall). Hearing thresholds are set from the review's distances for a
/// representative source at cruise (1 body length a second), emission `speed × length`:
/// a walking Veilhound emits 1.4 × 1.4 = 1.96. Tremor's floor is the patrol's `tremor_turn`
/// (a walking ripple-snail at the tremor radius), for every lineage alike. Smell floors are
/// the levels the scent field holds at the review's distances from a still adult source at
/// steady state on open ground ([`crate::scent`]'s calibration note).
///
/// The Veilhound's table is **live** since S1; S2 turns on the frondgrazer's, the loftstrider's,
/// the seedporter's and the littershredder's ([`crate::vigil`]), S3 the bellwing's and the
/// capgnawer's (their light sense, [`crate::light`]). The ripple-snail and colonist also
/// have live tables; the lanternjaw keeps its interim patrol senses, and the colony uses
/// its own observation.
pub fn senses_of(founder: Founder) -> SenseTable {
    use crate::ScentChannel::{Grazer, Hunter, SmallPrey};
    use crate::scent::{SMELL_AT_2_5_M, SMELL_AT_2_M, SMELL_AT_3_5_M, SMELL_AT_6_M};
    // RHYTHMS-CADENCE: every lineage senses a quarter farther after half a second still (a
    // modest gain; Kramer & McLaughlin 2001 on intermittent locomotion), untuned.
    let t = SenseTable { still_gain: 1.25, still_settle_s: 0.5, ..SenseTable::default() };
    match founder {
        // Eyeless (dossier): substrate tremor ~1 m, 2 m for heavy steps; litter chemistry is
        // its own detritus field.
        Founder::Blind => SenseTable { live: true, tremor_m: 2.0, tremor_min: 0.003, scent: Some(SmallPrey), ..t },
        // Coarse silhouettes at 1 m by day and 0.5 m dim over 240°, motion over shape;
        // substrate vibration 1–1.5 m; fungal chemistry is its own field.
        // S3 (D2): live; its fungal chemistry leads (its forager's `Chem`), and a weak cyan
        // light sense (glowcaps, lures) to 1.5 m pulls a hungry one with no fungal scent near.
        Founder::Capgnawer => SenseTable {
            live: true,
            sight_m: 1.0,
            sight_night_m: 0.5,
            sight_still_fraction: 0.5,
            sight_half_angle_deg: 120.0,
            tremor_m: 1.5,
            tremor_min: 0.003,
            scent: Some(SmallPrey),
            light_m: 1.5,
            light_min: 0.05,
            ..t
        },
        // Shadow and looming at 0.5 m by day, 0.25 m dim over 180°; a large walker felt at
        // ~1 m; film chemistry is its own field.
        // Live (AMPHIBIOUS-SNAIL): its retraction reads the record.
        Founder::RippleSnail => SenseTable {
            live: true,
            sight_m: 0.5,
            sight_night_m: 0.25,
            sight_still_fraction: 0.5,
            sight_half_angle_deg: 90.0,
            tremor_m: 1.0,
            tremor_min: 0.003,
            scent: Some(SmallPrey),
            ..t
        },
        // Moving bodies at 8 m by day and 4 m at night, static at 5 and 2 (0.625); 300° from
        // its eye stalks; a walking Veilhound heard at 6 m, a running one to 8 m; predator
        // odour at 3–4 m; ~1 m of footfall.
        // S2: live; head down while cropping it sees a quarter of its range (Astra's "reduced
        // clarity while cropping"); it weighs its six nearest herd-mates (HERD-PULL: three
        // until 2026-10-09; its many eyes count up to four and its pull fades past four).
        Founder::Browser => SenseTable {
            live: true,
            feeding_sight_fraction: 0.25,
            kin_tracks: 6,
            sight_m: 8.0,
            sight_night_m: 4.0,
            sight_still_fraction: 0.625,
            sight_half_angle_deg: 150.0,
            hearing_m: 8.0,
            hearing_min: 1.96 / 6.0,
            tremor_m: 1.0,
            tremor_min: 0.003,
            smell_min: SMELL_AT_3_5_M,
            scent: Some(Grazer),
            ..t
        },
        // 360° from the eye ring: moving bodies at 12 m by day, 6 at night, static at 8 and
        // 4; large-body movement heard at 8 m, louder to 10; ~2 m of ground disturbance;
        // animal odour at 2–3 m.
        // CALLS-REST (behaviour-AI §2.1): it weighs four of its family (kin 1 -> 4), so a
        // family member can see its group.
        Founder::Loftstrider => SenseTable {
            live: true,
            kin_tracks: 4,
            sight_m: 12.0,
            sight_night_m: 6.0,
            sight_still_fraction: 8.0 / 12.0,
            sight_half_angle_deg: 180.0,
            hearing_m: 10.0,
            hearing_min: 1.96 / 8.0,
            tremor_m: 2.0,
            tremor_min: 0.003,
            smell_min: SMELL_AT_2_5_M,
            scent: Some(Grazer),
            ..t
        },
        // D3: no form vision. S3: live; one photoreceptor (near-IR and cyan) reads the brightest still
        // beacon to 4 m (Astra: flowers ~4 m by day, a lure 2–3 m against the dark) and a
        // looming shadow within 1 m; floral smell on the nectar channel to ~6 m (Astra 4–6);
        // perch vibration over ~0.5 m.
        Founder::Bellwing => SenseTable {
            live: true,
            tremor_m: 0.5,
            tremor_min: 0.003,
            smell_min: SMELL_AT_6_M,
            scent: Some(SmallPrey),
            light_m: 4.0,
            light_min: 0.05,
            nir: true,
            // FLOWER-FRUIT: a glowcap draws it within about a metre, not across a cave.
            cyan_m: 1.0,
            loom_m: 1.0,
            ..t
        },
        // RS-SEAMS: a counted lineage has no body to sense with (its pods sense nothing).
        Founder::Rimling => t,
        // RS-SEAMS: a day bird that hunts fliers by eye: the seedporter's senses with sight to
        // 18 m by day (a starting knob; the next package tunes it with its hunting).
        Founder::Skewgaze => SenseTable { sight_m: 18.0, ..senses_of(Founder::Seedporter) },
        // The review raises it to the Veilhound's 16 m by day (3 m at night), the best still
        // recognition in the community, about 180° with a forward binocular centre; predator
        // movement heard around 6 m; branch movement ~0.5 m; odour ~2 m.
        Founder::Seedporter => SenseTable {
            live: true,
            sight_m: 16.0,
            sight_night_m: 3.0,
            sight_still_fraction: 1.0,
            sight_half_angle_deg: 90.0,
            hearing_m: 8.0,
            hearing_min: 1.96 / 6.0,
            tremor_m: 0.5,
            tremor_min: 0.003,
            smell_min: SMELL_AT_2_M,
            scent: Some(Grazer),
            ..t
        },
        // Moving small prey at 4 m by day and 3 at night, still at half; ~220°; local rustling
        // at 1–2 m (a walking littershredder, 0.375 × 0.375, at 1.5 m) and a Veilhound's
        // footfalls to 3 m; strong substrate tremor 2–3 m; live-prey odour 2–3 m (carrion
        // carries farther by its source).
        Founder::Lanternjaw => SenseTable {
            sight_m: 4.0,
            sight_night_m: 3.0,
            sight_still_fraction: 0.5,
            sight_half_angle_deg: 110.0,
            hearing_m: 3.0,
            hearing_min: 0.375 * 0.375 / 1.5,
            tremor_m: 3.0,
            tremor_min: 0.003,
            smell_min: SMELL_AT_2_5_M,
            scent: Some(Hunter),
            ..t
        },
        // The Veilhound (`chorister`), from wolves and lions at the terrarium's scale, the branch's
        // values (VEILHOUND-SEARCH) kept: sight 16 m by day over 240° (half the ring: it sees
        // across the map in the open, terraces still hide what lies below them), a still body as
        // far as a moving one; 9 m at night (Astra's 8–10; it stays a day hunter, D4); hearing
        // 10 m, the territory radius, of a frondgrazer moving at 0.05 m/s (the branch's
        // threshold for its main prey: 0.05 × 0.75 / 10); ~1 m of footfall; smell ~6 m.
        // CALLS-REST (behaviour-AI §2.1): it weighs its pack (kin 1 -> 4; BONDS stage 1: 4 -> 6),
        // so a pack member can see its group.
        Founder::Chorister => SenseTable {
            live: true,
            // BONDS stage 1: six kin, half kept for its strongest bonds in range.
            kin_tracks: 6,
            kin_bonded_share: 0.5,
            sight_m: 16.0,
            sight_night_m: 9.0,
            sight_still_fraction: 1.0,
            sight_half_angle_deg: 120.0,
            hearing_m: 10.0,
            hearing_min: 0.05 * 0.75 / 10.0,
            tremor_m: 1.0,
            tremor_min: 0.003,
            smell_min: SMELL_AT_6_M,
            scent: Some(Hunter),
            ..t
        },
        // COLONY C1: the colony senses nothing through the shared senses; its observation is
        // built by its own phase (colony plan §5, C5).
        Founder::Colony => SenseTable::default(),
        // COLONIST-BODY: a primate's senses, the seedporter's (16 m by day, 3 m at night, a
        // still body as far as a moving one, a forward 180°; a moving predator heard at 6–8 m;
        // odour ~2 m), from eyes a metre up; it weighs six of its own (a group of settlers, the
        // frondgrazer's herd count) and lays a large warm body's scent, the grazer's channel.
        Founder::Colonist => SenseTable {
            live: true,
            kin_tracks: 6,
            sight_m: 16.0,
            sight_night_m: 3.0,
            sight_still_fraction: 1.0,
            sight_half_angle_deg: 90.0,
            hearing_m: 8.0,
            hearing_min: 1.96 / 6.0,
            tremor_m: 0.5,
            tremor_min: 0.003,
            smell_min: SMELL_AT_2_M,
            scent: Some(Grazer),
            ..t
        },
    }
}

/// **The coat factors, proposed from each body** (`design/animal-body-reimagining-2026-09-24.md`
/// and the roster briefs): how readily an awned grass seed holds to the coat. Plates and
/// shells shed burrs; bristles, folds and legs that wade through a sward catch them.
/// Wrysk judges these; they are knobs (`fauna.founders.<lineage>.burr_coat`).
pub fn burr_coat_of(founder: Founder) -> f64 {
    match founder {
        // The littershredder: a low segmented body under smooth plates, but six legs and
        // plate seams in the litter: a little.
        Founder::Blind => 0.3,
        // The frondgrazer: a sward grazer whose legs and belly brush the turf all day; the
        // saddle shield is smooth, the rest is not.
        Founder::Browser => 0.6,
        // The lanternjaw: a low scorpid of overlapping plates, still for long ambushes.
        Founder::Lanternjaw => 0.3,
        // The capgnawer: bristle tufts on its back, the catchiest coat on the roster.
        Founder::Capgnawer => 0.8,
        // The loftstrider: long legs wading through grass, the body far above it.
        Founder::Loftstrider => 0.4,
        // The ripple-snail: a shell and a wet mantle, and it lives in the water.
        Founder::RippleSnail => 0.1,
        // The bellwing: a small flyer; only when grounded (the burr pass reads that).
        Founder::Bellwing => 0.3,
        // The seedporter: skin membranes and grasping limbs, mostly up in the crowns.
        Founder::Seedporter => 0.5,
        // The Veilhound: a six-footed runner under back plates that crosses the open
        // hills at a run; legs and the call membrane's folds catch.
        Founder::Chorister => 0.5,
        // The colony (COLONY C1) is anchored in a crown: no coat, no burrs.
        Founder::Colony => 0.0,
        // The colonist: clothes and legs through the grass, the seedporter's half.
        Founder::Colonist => 0.5,
        // RS-SEAMS: the rimling has no body; the skewgaze is a flyer, as the bellwing.
        Founder::Rimling => 0.0,
        Founder::Skewgaze => 0.3,
    }
}

/// **The GUT-MASS gut** (Wrysk 2026-10-09 Q10, shipped 2026-10-10 as preset lines; moved to
/// the code by MASS-DEFAULT 2026-10-15): each lineage's gut ceiling at 7x its maintenance,
/// one factor `S` per lineage over the placeholder gut (bite x `S`, every digestion time /
/// `S`; budget: the training plan, GUT-MASS). The values are the presets' own. Set for the
/// foods the presets set: the seven older classes, and the larva only for the seedporter
/// (SP-PROTEIN); a lineage that eats no larva keeps the placeholder's larva time.
/// **ECO-C3 gut sizing** (Stage B `P4`, `180x` metabolic / `1,095x` life-history clock):
/// derives each food class's digestion time constant `tau = yield * stomach_k / (scope_e * upkeep)`
/// and `bite_per_body_s = 2 * stomach_k / primary_tau` directly from each lineage's own
/// `maintenance_per_s`, `yield_by_food`, and target absorption scope (`scope_e`).
fn gut_mass_gut(founder: Founder, p: &mut FounderPhysiology) {
    let (stomach_k, mass_exp, scope_e) = match founder {
        Founder::Bellwing => (0.030, 0.65, 10.0),
        Founder::RippleSnail => (0.020, 0.55, 7.0),
        Founder::Blind | Founder::Capgnawer => (0.025, 0.55, 7.0),
        // RS-SEAMS: the skewgaze on the fruit eaters' gut, the rimling on the leaf eaters'.
        Founder::Seedporter | Founder::Colonist | Founder::Skewgaze => (0.050, 0.75, 7.0),
        Founder::Browser | Founder::Loftstrider | Founder::Rimling => (0.060, 0.75, 7.0),
        // Lanternjaw includes first-instar carrion throughput factor (0.25 at hatch) so
        // juveniles still reach breeding size in ~12-15% of their 16 h lifespan.
        Founder::Lanternjaw => (0.150, 0.65, 21.18),
        Founder::Chorister => (0.200, 0.65, 9.0),
        // COLONY C1: the colony has no gut; its placeholder gut stays.
        Founder::Colony => return,
    };
    let upk = p.core.maintenance_per_s.max(1e-12);
    p.gut.stomach_k = stomach_k;
    p.gut.mass_exponent = mass_exp;
    let primary_food = match founder {
        Founder::Blind => crate::Food::Litter,
        Founder::Capgnawer => crate::Food::CapTissue,
        Founder::RippleSnail => crate::Food::Film,
        Founder::Bellwing => crate::Food::Nectar,
        Founder::Seedporter => crate::Food::Fruit,
        Founder::Browser | Founder::Loftstrider | Founder::Rimling => crate::Food::Foliage,
        // RS-SEAMS: rimlings, taken as larva-class prey, are its main food.
        Founder::Skewgaze => crate::Food::Larva,
        Founder::Lanternjaw | Founder::Chorister | Founder::Colonist => crate::Food::Carrion,
        Founder::Colony => return,
    };
    for food in crate::Food::ALL {
        let y = p.yield_for(food).max(0.10);
        p.gut.digestion_s[food.index()] = (y * stomach_k) / (scope_e * upk);
    }
    let primary_tau = p.gut.digestion_s[primary_food.index()];
    p.gut.bite_per_body_s = (2.0 * stomach_k) / primary_tau;
}

/// FLOOD-TICK-TESTS: main's motor sub-step and walk, the slow reference for the package's.
#[cfg(test)]
#[path = "body_flood_tick_old.rs"]
pub(crate) mod flood_tick_old;

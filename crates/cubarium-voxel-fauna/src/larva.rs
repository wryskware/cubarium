//! **The bellwing larva field** (LARVA, `design/larva-nuts-plan-2026-10-12.md` §3-§5;
//! Wrysk 2026-10-12: "go for both").
//!
//! A lineage with a [`Larva`] table (the bellwing's) lays its clutches into this field, not
//! onto a face: a **density on a host's leaves**, keyed by host — a latticevine
//! ([`LarvaHost::Vine`]) or a crowned vaulttree ([`LarvaHost::Stand`]). Each host holds at
//! most [`Larva::cohorts_max`] cohorts, each a count of larvae of one body with their
//! tissue, mineral and energy, merging its two oldest when a new clutch would make one
//! more (the seed-cohort precedent). Larvae are undrawn ("a for now, art later").
//!
//! Every [`Larva::step_s`] seconds each host's cohorts, in order:
//! 1. **die** at the background rate `death_per_s` plus the crowding rate
//!    `crowd_death_per_s · ρ / crowd_per_m2` (parasites, disease; ρ the lineage's larvae per
//!    m² of floor at the step's start, BW-CYCLE), expected count `n · exp(−μ dt)`, their
//!    tissue to the host's litter;
//! 2. **age**, and past `incubation_s` **grow** exponentially toward the emergence size
//!    over `period_s`, paying the lineage's upkeep, as far as the leaf they take funds it:
//!    tissue built ≤ `foliage_yield` × leaf and ≤ the leaf's mineral / `n_tissue`; the
//!    absorbed rest is respired, the unabsorbed rest and its unused mineral go to litter as
//!    frass. An upkeep the leaf cannot pay comes off the tissue (its mineral to litter), and
//!    larvae unfed for [`Larva::starve_s`] die (`died_starved`);
//! 3. **emerge**: a cohort whose larvae reach the emergence size joins its lineage's
//!    **pool of ready larvae** (count, tissue, mineral, energy; no death, no upkeep), and
//!    each whole larva the pool then holds emerges at that host as one adult body with a
//!    pool larva's share. No fractional adult is lost (LARVA-FIX).
//!
//! **RS-RIMLING**: the rimling's young live here too ([`Larva::RIMLING`]), hatched from the
//! soil eggs ([`crate::rimling_eggs`], [`hatch_onto`]) rather than laid by a body. Its table
//! hosts every leafy photosynthetic stand ([`hosts_stand`]), a vine's faces near the young's
//! anchor ([`Larva::vine_reach_m`]) and, in field mode, ground-cover patches
//! ([`LarvaHost::Field`], [`Larva::field_patch_m`]). Being a counted lineage, its ready young
//! leave as whole heads into a pod at their host ([`crate::pods::emerge`]); the fraction of a
//! head stays, ready, at the host.
//!
//! A host that no longer exists (its stand gone, its vine gone from the cover) drops its
//! larvae to litter. A host that stands but offers no leaf this step (a dormant or leafless
//! vine, a vaulttree with no edible leaf) keeps them: they pay upkeep from tissue and starve
//! (LARVA-FIX: real larvae on a defoliated plant starve; they do not vanish). Seedporters eat
//! larvae ([`take_larvae`]) and browsers take them by accident with a vaulttree's leaves
//! ([`browse_larvae`]). The field grazes through the plant layer's own take APIs, so
//! organic matter, mineral and energy only move; [`LarvaLedger`] books every flow.

use std::collections::BTreeMap;

use cubarium_voxel::{DT, VoxelView};
use cubarium_voxel_flora::{
    DepositKind, Face as VineFace, FaceLayer, Flora, FloraView, Site, Species as Plant, Stand, Taken, VineId,
};
use serde::{Deserialize, Serialize};

use crate::{Animal, FaunaCore, Food, Founder};

/// **A larva lineage's table** ([`crate::FounderPhysiology::larva`]). Every number is a
/// knob with a registry row (`fauna.founders.<lineage>.larva.*`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Larva {
    /// The chance a clutch goes to a crowned vaulttree rather than a latticevine (a keyed
    /// draw per clutch). Wrysk 2026-10-12: "i would split the larvae between vaault tree and
    /// latticevine": 0.5. BW-OUTBREAK (Wrysk 2026-10-27, "C sounds okay"): 1.0 for now, so a
    /// boom can strip the crowns it lives on and crash; a vine regrows a stripped face in
    /// ~5 min from an uncapped reserve, so larvae on vines never run out. At share 1 a
    /// clutch waits for a crown, and at share 0 it waits for a vine. Back to a split once vines pay for being
    /// eaten (`design/7_Research/bellwing-outbreak-2026-10-27/budget.md`).
    pub vaulttree_share: f64,
    /// The larval period, seconds: hatch to emergence size at full food. 4 h, today's
    /// hatch-to-adult median (245 min), visible in an 8-h check.
    pub period_s: f64,
    /// Background death rate, per second, whatever the crowding (disease and the parasitoids
    /// no body plays). 8.3e-5 (0.3/h) since COLONY C2 (`design/colony-plan-2026-10-18.md`
    /// §3, `runs/bw-colony/read.txt` §6): the tree-guard colonies, on by default
    /// (`fauna.colony.found_per_host`), take the parasitoid's role and carry the rest of the
    /// old 1.5e-4 (0.55/h), which was set so emergence matched the adults of its day and is
    /// the value to restore for a colony-off run. With crowding on (BW-CYCLE's steady
    /// setting, colonies off) it is 2.78e-5 (0.1/h) and crowding carries the rest.
    pub death_per_s: f64,
    /// **Crowding** (BW-CYCLE): the death rate disease and parasitoids add, per second, when
    /// the lineage's larvae stand at [`Larva::crowd_per_m2`] over the world's floor; linear in
    /// the density, so it is the term that rises with numbers and holds them. Real forest
    /// moths are kept below defoliating levels by enemies whose toll rises with larval density
    /// (Varley & Gradwell 1968; baculovirus epizootics, Anderson & May 1981). A lumped field,
    /// as the atmosphere is: one density per lineage per field step. 1.11e-4 (0.4/h).
    pub crowd_death_per_s: f64,
    /// The density, larvae (eggs included) per m² of floor (world width × depth), at which
    /// crowding adds [`Larva::crowd_death_per_s`]; 0 turns crowding off. **Off by default**
    /// (Wrysk 2026-10-16: a self-contained ecosystem should be held by its eaters, and cycles
    /// are fine; keep crowding as a switch to hold bellwings steady in unrelated runs). The
    /// steady setting: 0.5 (480 larvae on the 80 × 12 m wide world) with `death_per_s`
    /// 2.78e-5 and `founding_emerge_per_h` 17.
    pub crowd_per_m2: f64,
    /// Emergence body, × `body_max`: adult insects do not grow. 1.0.
    pub emerge_body_fraction: f64,
    /// An emerging adult's reserve, × its body (a moth's fat body). 1/6, the share today's
    /// hatchling egg carried.
    pub emerge_reserve_fraction: f64,
    /// Tissue built per unit of leaf eaten, at most (the leaf's mineral may bind lower).
    /// Real caterpillar ECI on tree leaves is ~0.1-0.2 (Scriber & Slansky 1981), and a gypsy
    /// moth larva eats ~7-20× its final mass. 0.15 (BW-OUTBREAK; was 0.4, which left the
    /// crown larva eating 2.6× its tissue): ~7× on vine and vaulttree alike.
    pub foliage_yield: f64,
    /// Cohorts a host holds at most; a new clutch merges the two oldest. 3.
    pub cohorts_max: u32,
    /// A host is food in sight when its hatched larvae number at least this. 1.
    pub visible_count: f64,
    /// The field's clock, seconds: deaths, growth and emergence run this often. 10 s, short
    /// against the larval period, so a whole field costs little.
    pub step_s: f64,
    /// A layer lays at a vaulttree when its body is within this of the crown's disc,
    /// metres. 0.25.
    pub lay_reach_m: f64,
    /// Founding: adults the founding cohorts are sized to emerge per hour. ~15/h, the hourly
    /// maturing of its day (17/h with crowding on, the budget's steady emergence).
    pub founding_emerge_per_h: f64,
    /// Founding: the this many hosts offering the most leaf now (a vine's leafy faces, a
    /// vaulttree's edible foliage; nearer the founders first among equals) take the founding
    /// cohorts, each in proportion to its leaf. 12.
    pub founding_hosts: u32,
    /// A hatched larva whose leaf does not pay its upkeep for this long dies
    /// (`died_starved`); a step that pays its upkeep in full resets the clock, a step that
    /// pays part runs it by the unpaid share. Early-instar caterpillars die within ~1-3 days
    /// unfed against a 2-4-week larval period (recalled from the rearing literature, not a
    /// measured source), about an eighth of it: 1800 s of the 4-h period.
    pub starve_s: f64,
    /// **Cover** (BW-COVER, Wrysk 2026-11-04, "you can do your suggestion": crowns only, plus
    /// cover in thick foliage): the share of a crown's larvae, eggs included, that a searching
    /// eater cannot find when the crown holds its full foliage ([`crown_fullness`] 1). Every
    /// larva eater (seedporter, tree-guard colony, browser) finds only the rest
    /// ([`exposed`]); background loss is not a search and is untouched. A larva deep in a
    /// dense crown is hard to find, one on a stripped crown easy, so a boom on leafy trees
    /// is eaten as it strips them. 0.7: on a full crown about a third of the larvae are
    /// where a searcher looks (a plausible start, not a measurement). Vines carry no cover.
    pub cover_full: f64,
    /// The cover's curve over the crown's fullness `f` (0 stripped, 1 full):
    /// `cover = cover_full · f^cover_shape`. 2: cover thins faster than the leaf (a crown at
    /// half its foliage hides a quarter of what a full one does), so most of the losses fall
    /// on thin crowns. 1 is linear.
    pub cover_shape: f64,
    /// **Spread over the crowns** (ECO-BW, Wrysk 2026-11-30: "spread clutches to unused leafy
    /// crowns (stop piling onto the nearest crown)"), a switch: a layer choosing among the
    /// leafy crowns in her nest search takes the one with the fewest larvae (eggs included)
    /// for its edible leaf, the nearest of those equally loaded, so an unused leafy crown
    /// wins over a used one; she lays on the crown she is at only when it is that one. Many
    /// moths and butterflies avoid laying where eggs or larvae of their own kind already
    /// are (host-marking and larval cues; recalled from the oviposition literature, not a
    /// measured source). There is no cap: with every crown loaded she still lays, on the
    /// least loaded. **true**; false is the nearest crown, the rule before.
    #[serde(default = "yes")]
    pub lay_least_loaded: bool,
    /// **Feed before a laying flight** (ECO-BW, Wrysk 2026-11-30: "let starving bellwings feed
    /// before taking a laying trip"; asked what a starving layer with no food in reach does:
    /// "no food in reach means search for food.. but if its able to lay like its full of eggs
    /// and about to burst lol then i dont see the harm in it laying before eating"), a switch:
    /// a layer who is **starving** — her emergency latch on ([`crate::Animal::emergency`]: on
    /// at her lineage's `wake_hunger`, off below `emergency_clear_hunger`, the line at which
    /// every lineage stays up to forage) — and **not full of eggs** ([`full_of_eggs`]) sets out
    /// for no host she is not already at: her own steering, which feeds her or searches for
    /// food, goes on, and the flight waits until the latch clears or she is full of eggs. At a
    /// host she is already at she still lays (that is no trip). **true**; false: she flies
    /// whatever her reserve, the rule before. The thresholds are the latch's and the brood's
    /// own knobs; this adds none.
    #[serde(default = "yes")]
    pub lay_feed_first: bool,
    /// **Any leafy plant is a host** (RS-RIMLING; Wrysk 2026-12-03, "just any leaves will be
    /// fine"), a switch: the lineage's young live on every photosynthetic stand with edible
    /// leaf ([`leafy_stand`]: never the glowcap's fungal cap), on latticevines, and, with the
    /// ground cover in field mode, on its patches ([`Larva::field_patch_m`]). false: crowned
    /// vaulttrees and latticevines only ([`stand_hosts`], the reference table's rule). The
    /// tree-guard colony's own anchor stays the crowned vaulttree whatever this says.
    #[serde(default)]
    pub any_leafy_host: bool,
    /// **Face-local feeding on a vine** (RS-RIMLING: a mouth never feeds across the map),
    /// metres: a vine host's young feed only on its leafy faces within this of their anchor
    /// face, and the anchor follows the leafiest of those each step (so they move along the
    /// vine with the leaf, never farther than this a step). 0: the whole vine feeds them, in
    /// proportion to each face's leaf (the reference table's rule). 0.5 for the rimling: a
    /// leafhopper's reach over a few minutes of crawling (a plausible start, not measured).
    #[serde(default)]
    pub vine_reach_m: f64,
    /// **Ground-cover patches** (RS-RIMLING, plan §2 "Attached young"), metres: with the cover
    /// in field mode, the side of the square (and its height band) a patch host covers; one
    /// host per patch and cover species ([`LarvaHost::Field`]), so a meadow holds a patch key
    /// where it would hold thousands of cell keys. 0: no field hosts. 2 for the rimling.
    #[serde(default)]
    pub field_patch_m: f64,
}

fn yes() -> bool {
    true
}

/// **Full of eggs** (ECO-BW, the owner's "full of eggs and about to burst"): what she holds for
/// eggs pays for her full clutch — the most she ever lays at once, the full clutch her reserve
/// cap pays for ([`crate::Reproduction::full_clutch`], what a full-clutch wait waits for), plus
/// the floor. What she holds for eggs is her brood where her lineage keeps one (the part of her
/// reserve earmarked for her next clutch, which hunger does not count: full at its
/// [`crate::Reproduction::brood_target`]), else her whole reserve, which pays for a clutch
/// directly (the bellwing: `brood_share` 0). False when her cap pays for no clutch.
pub(crate) fn full_of_eggs(a: &crate::Animal, sc: &crate::SpeciesConfig) -> bool {
    let rule = sc.reproduction;
    let full = rule.full_clutch(sc.reserve_of(a.body));
    if full == 0 {
        return false;
    }
    let held = if rule.brood_share > 0.0 { a.reproduction.brood_held(a.reserve) } else { a.reserve };
    held >= f64::from(full) * rule.egg_organic + rule.surplus_floor
}

/// **She feeds before a laying flight** ([`Larva::lay_feed_first`]): the switch on, starving
/// (her emergency latch) and not full of eggs ([`full_of_eggs`]). Reads her own body only.
pub(crate) fn feeds_first(t: &Larva, a: &crate::Animal, sc: &crate::SpeciesConfig) -> bool {
    t.lay_feed_first && a.emergency && !full_of_eggs(a, sc)
}

impl Larva {
    /// **The larva field's reference table**: the bellwing's crown-larva life as it stood
    /// before BELLWING-LIFE (2026-12-07) retired it. No lineage carries a larva table by
    /// default now; the field and its eaters stay for a lineage that lives as larvae on a
    /// host's leaves (the rimling of the 2026-12-03 design note), and the field's tests install
    /// this table to exercise it.
    pub const BELLWING: Larva = Larva {
        vaulttree_share: 1.0,
        // ECO-C4a (P4, 8-h bio-year, 4-h bellwing adult life): 1-h larval period so adults
        // emerge within the first hour before founding adults age out, with ~49 % background
        // larval survival over 1 h and 1/8-period starvation window (450 s).
        period_s: 1.0 * 3600.0,
        death_per_s: 2.0e-4,
        crowd_death_per_s: 1.6 / 3600.0,
        crowd_per_m2: 0.0,
        emerge_body_fraction: 1.0,
        emerge_reserve_fraction: 1.0 / 6.0,
        foliage_yield: 0.15,
        cohorts_max: 3,
        visible_count: 1.0,
        step_s: 10.0,
        lay_reach_m: 0.25,
        founding_emerge_per_h: 30.0,
        founding_hosts: 12,
        starve_s: 450.0,
        cover_full: 0.7,
        cover_shape: 2.0,
        lay_least_loaded: true,
        lay_feed_first: true,
        any_leafy_host: false,
        vine_reach_m: 0.0,
        field_patch_m: 0.0,
    };

    /// **The rimling's young** (RS-RIMLING; design note `design/rimling-bird-bellwing-2026-12-03.md`
    /// Table 3 and the plan's §2): attached under the leaves of any leafy plant about 3 world
    /// days, keeping leaf at the other leaf eaters' 0.45; half of those hatched die before
    /// flight, half of these to their eaters, so a background death of about a quarter over the
    /// period. They arrive hatched from the soil ([`crate::rimling_eggs`]) and leave as whole
    /// heads into a pod at their host ([`crate::pods`]); no body ever lays here. Every number a
    /// starting knob (`fauna.founders.rimling.larva.*`).
    pub const RIMLING: Larva = Larva {
        // Unread: no body lays into the field (the soil eggs hatch onto the nearest host).
        vaulttree_share: 1.0,
        // About 3 world days (the note).
        period_s: 3.0 * 720.0,
        // A quarter of those hatched over the period: -ln(0.75) / 2160 s.
        death_per_s: 1.3e-4,
        crowd_death_per_s: 0.0,
        crowd_per_m2: 0.0,
        emerge_body_fraction: 1.0,
        emerge_reserve_fraction: 1.0 / 6.0,
        // The other leaf eaters' yield (the note's 0.45).
        foliage_yield: 0.45,
        cohorts_max: 3,
        visible_count: 1.0,
        step_s: 10.0,
        lay_reach_m: 0.25,
        // Founding is explicit for the rimling ([`crate::pods`]'s founding), never this.
        founding_emerge_per_h: 0.0,
        founding_hosts: 0,
        // Half a world day unfed (the reference table's eighth of the period, rounded up).
        starve_s: 360.0,
        cover_full: 0.7,
        cover_shape: 2.0,
        lay_least_loaded: true,
        lay_feed_first: true,
        any_leafy_host: true,
        vine_reach_m: 0.5,
        field_patch_m: 2.0,
    };
}

/// The plant a host is: the larvae live on its leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum LarvaHost {
    /// A latticevine, by its id.
    Vine(VineId),
    /// A stand, by its stand id (a crowned vaulttree for the reference table; any leafy stand
    /// for a table with [`Larva::any_leafy_host`]). The id is never reused, so a new stand on
    /// the same face never inherits the young.
    Stand(u64),
    /// **A ground-cover patch** (RS-RIMLING): the field-mode cover of one `species` in the
    /// patch whose grid corner is `anchor` ([`patch_anchor`]: a cube [`Larva::field_patch_m`]
    /// on a side, so terraces one above another never alias).
    Field { anchor: Site, species: Plant },
}

/// **The patch a field cell belongs to** (RS-RIMLING): the corner of its cube of `n` voxels a
/// side, on a grid from the world's origin.
pub fn patch_anchor(site: Site, n: u32) -> Site {
    let n = n.max(1);
    Site { x: site.x / n * n, y: site.y / n * n, z: site.z / n * n }
}

/// A patch's side in voxels for table `t` on voxels of `voxel_m`: 0 when it has no field hosts.
pub fn patch_cells(t: &Larva, voxel_m: f64) -> u32 {
    if !(t.field_patch_m > 0.0) || !(voxel_m > 0.0) {
        return 0;
    }
    ((t.field_patch_m / voxel_m).round() as u32).max(1)
}

/// One cell of a field patch: its site, the species' edible leaf there and what it would hold
/// above its floors at full foliage, its mineral and organic matter.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PatchCell {
    pub(crate) site: Site,
    pub(crate) edible: f64,
    pub(crate) full: f64,
    pub(crate) mineral: f64,
    pub(crate) organic: f64,
}

/// **The cells of a field patch** (RS-RIMLING): every field cell of `species` in the cube of
/// `n` voxels at `anchor` (none past the world's edges), in site order, with its edible leaf
/// ([`cubarium_voxel_flora::groundcover::stock_reach`]). A cell whose stock has no cover is
/// left out.
pub(crate) fn patch_cells_of(fv: &FloraView<'_>, anchor: Site, species: Plant, n: u32) -> Vec<PatchCell> {
    let mut out = Vec::new();
    if fv.field.is_empty() || n == 0 {
        return out;
    }
    // Columns past the world's edge hold no cells.
    let x1 = anchor.x.saturating_add(n);
    let z1 = anchor.z.saturating_add(n - 1);
    let y1 = anchor.y.saturating_add(n);
    for x in anchor.x..x1 {
        for cell in fv.field.column_window(x, anchor.z, z1) {
            if cell.site.y < anchor.y || cell.site.y >= y1 {
                continue;
            }
            let Some(s) = cell.stock(species) else { continue };
            if !(s.cover > 0.0) {
                continue;
            }
            let (edible, full) = cubarium_voxel_flora::groundcover::stock_reach(fv.config, cell.site, cell.faces, s, None);
            out.push(PatchCell { site: cell.site, edible: edible.max(0.0), full: full.max(0.0), mineral: s.mineral, organic: s.organic() });
        }
    }
    out.sort_by_key(|c| c.site);
    out
}

/// **A leafy stand** (RS-RIMLING): a plant (not the fungal place) of a photosynthetic species
/// holding edible leaf. Every such stand hosts a lineage with [`Larva::any_leafy_host`].
pub fn leafy_stand(fv: &FloraView<'_>, s: &Stand) -> bool {
    leafy_kind(fv, s) && fv.edible_foliage(s) > 0.0
}

/// [`leafy_stand`] but for its leaf: a plant (not the fungal place) of a photosynthetic species.
fn leafy_kind(fv: &FloraView<'_>, s: &Stand) -> bool {
    s.place != FaceLayer::Fungus && fv.config.species(s.species).trophic == cubarium_voxel_flora::Trophic::Photo
}

/// **Whether stand `s` hosts table `t`'s young**: any leafy stand ([`leafy_stand`]) for a table
/// with [`Larva::any_leafy_host`], else a crowned vaulttree with leaves ([`stand_hosts`]).
pub fn hosts_stand(t: &Larva, fv: &FloraView<'_>, s: &Stand) -> bool {
    if t.any_leafy_host { leafy_stand(fv, s) } else { stand_hosts(fv, s) }
}

/// [`hosts_stand`] but for its leaf: whether stand `s` is of a kind that hosts table `t`'s
/// young, so that it does when it holds edible leaf (BIRTH-HITCHES: a caller that reads the
/// leaf itself).
pub(crate) fn hosts_stand_kind(t: &Larva, fv: &FloraView<'_>, s: &Stand) -> bool {
    if t.any_leafy_host { leafy_kind(fv, s) } else { crowned_kind(s) }
}

/// The stand species larvae live on (his decision 1: latticevine and vaulttree).
pub const STAND_HOST: Plant = Plant::Vaulttree;

/// One cohort: `count` larvae (a density, not whole bodies) holding `organic` tissue in
/// all, with its `mineral` and `energy`, `age_s` since laid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cohort {
    pub count: f64,
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
    pub age_s: f64,
    /// Seconds unfed (upkeep unpaid, weighted by the unpaid share); at
    /// [`Larva::starve_s`] the cohort dies.
    #[serde(default)]
    pub unfed_s: f64,
    /// **The cohort's one mother** (BW-INHERIT): the scores of the bellwing that laid it, or,
    /// after a merge, of one of the merged cohorts' mothers picked in proportion to their
    /// larvae ([`pick_mother`]), never a blend. A founding cohort carries a fresh draw. Its
    /// adults are born of her ([`crate::temperament::at_birth`]); `None` draws them fresh.
    pub mother: Option<crate::Temperament>,
    /// **Its pesticide dose** (RS-SEAMS, the dose seam): the poison the cohort holds in all; 0
    /// in every world today (the colony cannot spray yet).
    #[serde(default)]
    pub dose: f64,
}

impl Cohort {
    /// One larva's tissue.
    pub fn body(&self) -> f64 {
        if self.count > 0.0 { self.organic / self.count } else { 0.0 }
    }

    /// The `share` of the cohort, count and currencies alike, taken out of it.
    fn take_share(&mut self, share: f64) -> (f64, Taken) {
        let s = share.clamp(0.0, 1.0);
        let out = if s >= 1.0 {
            (self.count, Taken { organic: self.organic, mineral: self.mineral, energy: self.energy })
        } else {
            (
                self.count * s,
                Taken { organic: self.organic * s, mineral: self.mineral * s, energy: self.energy * s },
            )
        };
        self.count -= out.0;
        self.organic -= out.1.organic;
        self.mineral -= out.1.mineral;
        self.energy -= out.1.energy;
        // The dose leaves with its share (RS-RIMLING: the dose seam; a caller that carries it
        // on reads it first).
        self.dose -= self.dose * s;
        if s >= 1.0 {
            *self = Cohort { age_s: self.age_s, unfed_s: self.unfed_s, mother: self.mother, ..Cohort::default() };
        }
        out
    }

    /// A cohort of `count` young hatched from the soil (RS-RIMLING): `paid` their whole
    /// matter, aged past the lineage's incubation (they arrive hatched), with `dose`.
    pub(crate) fn hatched(count: f64, paid: Taken, incubation_s: f64, dose: f64) -> Cohort {
        Cohort {
            count,
            organic: paid.organic,
            mineral: paid.mineral,
            energy: paid.energy,
            age_s: incubation_s.max(0.0),
            unfed_s: 0.0,
            mother: None,
            dose,
        }
    }
}

/// **A lineage's pool of ready larvae** (LARVA-FIX): emergence remainders, larvae that
/// reached the emergence size but not a whole adult, with what they carry. It takes no
/// death and no upkeep; each whole larva it holds emerges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReadyPool {
    pub count: f64,
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
    /// The pool's one mother (BW-INHERIT): picked between the remainder's and a joining
    /// cohort's in proportion to their larvae ([`pick_mother`]); its adults are born of her.
    pub mother: Option<crate::Temperament>,
}

impl ReadyPool {
    /// The `share` of the pool taken out of it (all of it at 1).
    fn take_share(&mut self, share: f64) -> Taken {
        let s = share.clamp(0.0, 1.0);
        if s >= 1.0 {
            let all = Taken { organic: self.organic, mineral: self.mineral, energy: self.energy };
            *self = ReadyPool::default();
            return all;
        }
        let t = Taken { organic: self.organic * s, mineral: self.mineral * s, energy: self.energy * s };
        self.count -= self.count * s;
        self.organic -= t.organic;
        self.mineral -= t.mineral;
        self.energy -= t.energy;
        t
    }
}

/// One host's larvae.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HostLarvae {
    pub lineage: Founder,
    /// The litter site: a vaulttree's root face, a vine's root face.
    pub site: Site,
    /// A vine host's face eggs were last laid on (where it is seen from), kept on one of
    /// its leafy faces.
    pub anchor: Option<VineFace>,
    pub cohorts: Vec<Cohort>,
    /// The host crown's [`crown_fullness`] on first occupation or after its latest field
    /// step, whichever is later. Zero for vines. The larvae's [`cover`] is read from it.
    #[serde(default)]
    pub crown_fullness: f64,
}

impl HostLarvae {
    /// Larvae past incubation (eggs are not seen and not eaten by a seedporter).
    pub fn hatched(&self, incubation_s: f64) -> (f64, f64) {
        self.cohorts
            .iter()
            .filter(|c| c.age_s >= incubation_s)
            .fold((0.0, 0.0), |(n, o), c| (n + c.count, o + c.organic))
    }

    pub fn count(&self) -> f64 {
        self.cohorts.iter().map(|c| c.count).sum()
    }

    pub fn organic(&self) -> f64 {
        self.cohorts.iter().map(|c| c.organic).sum()
    }
}

/// **The larva field**: every host's larvae, in host order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LarvaField {
    hosts: BTreeMap<LarvaHost, HostLarvae>,
    /// Each lineage's pool of ready larvae (LARVA-FIX).
    pool: Vec<(Founder, ReadyPool)>,
}

/// Field clutches recorded since the preceding census sample.
#[derive(Clone, Copy, Debug, Default)]
pub struct LayingSample {
    pub clutches: u64,
    pub distance_m: f64,
    pub held: u64,
    /// ECO-BW: adults whose laying flight waited for them to feed, starving and not full of
    /// eggs ([`Larva::lay_feed_first`]), each once per interval.
    pub fed_first: u64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LayingCensus {
    pub(crate) sample: LayingSample,
    pub(crate) held_by: rustc_hash::FxHashSet<u64>,
    pub(crate) fed_first_by: rustc_hash::FxHashSet<u64>,
}

cubarium_voxel::heap_struct!(LayingCensus { held_by, fed_first_by });

/// An empty field, for a view built without one (a renderer snapshot: larvae are undrawn).
pub static NO_LARVAE: LarvaField = LarvaField::new();

impl LarvaField {
    pub const fn new() -> LarvaField {
        LarvaField { hosts: BTreeMap::new(), pool: Vec::new() }
    }

    /// A lineage's pool of ready larvae (empty when it has none).
    pub fn pool_of(&self, lineage: Founder) -> ReadyPool {
        self.pool.iter().find(|(f, _)| *f == lineage).map(|(_, p)| *p).unwrap_or_default()
    }

    /// Ready larvae pooled, every lineage.
    pub fn pool_count(&self) -> f64 {
        self.pool.iter().map(|(_, p)| p.count).sum()
    }

    fn pool_mut(&mut self, lineage: Founder) -> &mut ReadyPool {
        let k = match self.pool.iter().position(|(f, _)| *f == lineage) {
            Some(k) => k,
            None => {
                self.pool.push((lineage, ReadyPool::default()));
                self.pool.len() - 1
            }
        };
        &mut self.pool[k].1
    }

    pub fn hosts(&self) -> impl Iterator<Item = (&LarvaHost, &HostLarvae)> {
        self.hosts.iter()
    }

    pub fn host(&self, host: LarvaHost) -> Option<&HostLarvae> {
        self.hosts.get(&host)
    }

    /// No host holds larvae and no pool holds ready ones.
    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty() && self.pool.iter().all(|(_, p)| !(p.count > 0.0) && !(p.organic > 0.0))
    }

    /// The field's organic matter: every host's larvae and the ready pools.
    pub fn organic(&self) -> f64 {
        self.hosts.values().map(HostLarvae::organic).sum::<f64>() + self.pool.iter().map(|(_, p)| p.organic).sum::<f64>()
    }

    pub fn mineral(&self) -> f64 {
        self.hosts.values().flat_map(|h| h.cohorts.iter()).map(|c| c.mineral).sum::<f64>()
            + self.pool.iter().map(|(_, p)| p.mineral).sum::<f64>()
    }

    pub fn energy(&self) -> f64 {
        self.hosts.values().flat_map(|h| h.cohorts.iter()).map(|c| c.energy).sum::<f64>()
            + self.pool.iter().map(|(_, p)| p.energy).sum::<f64>()
    }

    /// Larvae standing (eggs included), by host kind: `(vine, vaulttree)`.
    /// RS-RIMLING: a stand or a field patch is counted with the stands (not a vine).
    pub fn count_by_kind(&self) -> (f64, f64) {
        self.hosts.iter().fold((0.0, 0.0), |(v, s), (k, h)| match k {
            LarvaHost::Vine(_) => (v + h.count(), s),
            LarvaHost::Stand(_) | LarvaHost::Field { .. } => (v, s + h.count()),
        })
    }

    /// Larvae standing on hosts of one lineage, eggs included (the ready pool is not).
    pub fn count_of(&self, lineage: Founder) -> f64 {
        self.hosts.values().filter(|h| h.lineage == lineage).map(HostLarvae::count).sum()
    }

    /// Larval tissue standing on hosts of one lineage (the ready pool is not).
    pub fn organic_of(&self, lineage: Founder) -> f64 {
        self.hosts.values().filter(|h| h.lineage == lineage).map(HostLarvae::organic).sum()
    }
}

/// Three currencies, cumulative.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Books {
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
}

impl Books {
    pub fn add(&mut self, t: Taken) {
        self.organic += t.organic;
        self.mineral += t.mineral;
        self.energy += t.energy;
    }
}

/// **The larva field's books** ([`crate::FaunaLedger::larva`]), cumulative. Over any
/// interval, for each currency: field change = `eggs_in + founded_in + hatched_in + leaf_in −
/// emerged_out − eaten_seedporter_out − eaten_browser_out − eaten_colony_out − litter_out −
/// respired`
/// (organic: `respired_out`; energy: `heat_out`; mineral: none respired).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LarvaLedger {
    pub eggs_laid: u64,
    pub eggs_in: Books,
    /// Founding cohorts' larvae, and what they were introduced with.
    pub founded: f64,
    pub founded_in: Books,
    /// Leaf eaten by larvae, in all and by host kind (organic).
    pub leaf_in: Books,
    pub leaf_vine: f64,
    pub leaf_vaulttree: f64,
    /// RS-RIMLING: leaf eaten on ground-cover field patches (organic); `leaf_vaulttree` is every
    /// stand's (the reference table's hosts are vaulttrees).
    #[serde(default)]
    pub leaf_field: f64,
    /// RS-RIMLING: young hatched into the field from the soil eggs ([`crate::rimling_eggs`]),
    /// and what they carried in.
    #[serde(default)]
    pub hatched: f64,
    #[serde(default)]
    pub hatched_in: Books,
    pub emerged: u64,
    pub emerged_out: Books,
    /// Larvae eaten (count) and what they carried.
    pub eaten_seedporter: f64,
    pub eaten_seedporter_out: Books,
    pub eaten_browser: f64,
    pub eaten_browser_out: Books,
    /// Larvae and eggs killed by colonies (count) and what they carried (COLONY C2).
    #[serde(default)]
    pub eaten_colony: f64,
    #[serde(default)]
    pub eaten_colony_out: Books,
    /// Larvae dead (count): background, their host gone, starved (an emergence remainder
    /// is pooled, not killed: LARVA-FIX).
    pub died_background: f64,
    pub died_host: f64,
    pub died_starved: f64,
    /// **Cover diagnostics** (BW-COVER): larvae eaten on crowns by any eater (count), the sum
    /// of their host crown's fullness at each take (÷ `eaten_crown` is the mean fullness a
    /// larva was eaten at), and those eaten on a crown under [`THIN_CROWN`].
    #[serde(default)]
    pub eaten_crown: f64,
    #[serde(default)]
    pub eaten_crown_fullness: f64,
    #[serde(default)]
    pub eaten_thin: f64,
    /// Everything that went to litter: deaths, frass, an egg's unfunded share.
    pub litter_out: Books,
    pub respired_out: f64,
    pub heat_out: f64,
}

/// The lineage's larva table, if it has one.
pub(crate) fn table(fauna: &(impl crate::live::AsSee + ?Sized), lineage: Founder) -> Option<Larva> {
    let fauna = &fauna.see();
    fauna.config.founder(lineage).larva
}

/// The size at which a lineage's larvae emerge: its emergence body and reserve, per larva.
pub(crate) fn emerge_size(fauna: &(impl crate::live::AsSee + ?Sized), lineage: Founder) -> Option<(f64, f64)> {
    emerge_size_in(&fauna.see().config, lineage)
}

/// [`emerge_size`] from the configuration.
pub(crate) fn emerge_size_in(config: &crate::FaunaConfig, lineage: Founder) -> Option<(f64, f64)> {
    let t = config.founder(lineage).larva?;
    let sc = config.founder(lineage).core;
    let body = t.emerge_body_fraction.max(0.0) * sc.body_max;
    Some((body, body * (1.0 + t.emerge_reserve_fraction.max(0.0))))
}

/// The exponential growth rate toward emergence, per second: an egg's tissue to the
/// emergence size over `period_s`.
fn growth_rate(t: &Larva, egg: f64, target: f64) -> f64 {
    if egg > 0.0 && target > egg && t.period_s > 0.0 { (target / egg).ln() / t.period_s } else { 0.0 }
}

/// **A stand is a larva host** when it is a crowned vaulttree ([`STAND_HOST`],
/// `profile_stage >= 1`) holding edible foliage.
pub fn stand_hosts(fv: &FloraView<'_>, s: &Stand) -> bool {
    crowned_kind(s) && fv.edible_foliage(s) > 0.0
}

/// [`stand_hosts`] but for its leaf: a crowned vaulttree.
fn crowned_kind(s: &Stand) -> bool {
    s.species == STAND_HOST && s.profile_stage >= 1
}

/// **May this plant hold larvae an eater cannot see from where it is?** LARVA's part of the
/// seedporter's tree check ([`crate::treecheck::may_hold_hidden_food`] takes it in): a
/// crowned vaulttree with leaves ([`stand_hosts`]), or a latticevine that is not dormant, as
/// found at one of its leafy faces.
///
/// RS-RIMLING: a stand is such a host when any larva lineage's table hosts it ([`hosts_stand`]:
/// any leafy stand for the rimling).
pub(crate) fn may_hold_hidden_larvae(config: &crate::FaunaConfig, fv: &FloraView<'_>, host: crate::treecheck::Host<'_>) -> bool {
    match host {
        crate::treecheck::Host::Vine(v, face) => !v.dormant && face.owner == v.id && face.leafiness > 0.0,
        crate::treecheck::Host::Stand(s) => {
            config.founders.iter().filter_map(|p| p.larva).any(|t| hosts_stand(&t, fv, s))
        }
    }
}

/// The stand of host id `id` on `site`, if it still stands there.
fn host_stand<'a>(fv: &FloraView<'a>, site: Site, id: u64) -> Option<&'a Stand> {
    fv.stands_on(site)
        .iter()
        .find(|s| s.id == id && matches!(s.place, FaceLayer::Plant | FaceLayer::Under))
}

/// A crown's lowest foliage bottom and its top, metres above the world floor.
pub(crate) fn crown_band(fv: &FloraView<'_>, s: &Stand) -> Option<(f64, f64)> {
    crown_band_of(fv.layers(s))
}

/// [`crown_band`] of a stand's foliage layers `layers`.
pub(crate) fn crown_band_of(layers: impl IntoIterator<Item = cubarium_voxel_flora::StandLayer>) -> Option<(f64, f64)> {
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for l in layers {
        if l.stock > 0.0 {
            low = low.min(l.band_m[0]);
            high = high.max(l.band_m[1]);
        }
    }
    (low.is_finite() && high.is_finite()).then_some((low, high))
}

/// A leafy host crown's band if it fits below the laying flight ceiling.
pub fn laying_crown_band(
    fv: &FloraView<'_>, s: &Stand, voxel_m: f64, band_max_m: f64,
) -> Option<(f64, f64)> {
    if !stand_hosts(fv, s) {
        return None;
    }
    let (low, high) = crown_band(fv, s)?;
    if low - crate::surface_m(s.site.y, voxel_m) > band_max_m {
        return None;
    }
    Some((low, high))
}

/// **A crown's load** (ECO-BW): the larvae standing on stand `s` (eggs included, every
/// lineage's) per unit of its edible foliage, organic units; 0 for an unused crown. `None`
/// for a crown with no edible leaf (no host).
pub fn crown_load(fv: &FloraView<'_>, larvae: &LarvaField, s: &Stand) -> Option<f64> {
    let leaf = fv.edible_foliage(s);
    if !(leaf > 0.0) {
        return None;
    }
    let n = larvae.host(LarvaHost::Stand(s.id)).map_or(0.0, HostLarvae::count);
    Some(n.max(0.0) / leaf)
}

/// **A crown's fullness** (BW-COVER): its foliage over the foliage it holds when full, the
/// growth model's own cap `alpha · W` ([`cubarium_voxel_flora::SpeciesConfig::layer_capacities`]),
/// clamped to 0..1. A crown cropped to its grazing floor still reads its floor's share.
pub fn crown_fullness(fv: &FloraView<'_>, s: &Stand) -> f64 {
    let cap = fv.config.species(s.species).alpha * s.wood.max(0.0);
    if cap > 0.0 && s.foliage > 0.0 { (s.foliage / cap).clamp(0.0, 1.0) } else { 0.0 }
}

/// A host's fullness for its cover: a stand's crown ([`crown_fullness`]); a field patch's leaf
/// above its floors over what it holds there at full foliage (`n` its side in voxels,
/// RS-RIMLING); 0 for a vine (vines carry no cover).
fn host_fullness(fv: &FloraView<'_>, site: Site, host: LarvaHost, n: u32) -> f64 {
    match host {
        LarvaHost::Stand(id) => host_stand(fv, site, id).map_or(0.0, |s| crown_fullness(fv, s)),
        LarvaHost::Vine(_) => 0.0,
        LarvaHost::Field { anchor, species } => patch_fullness(&patch_cells_of(fv, anchor, species, n)),
    }
}

/// A patch's fullness: its edible leaf over its full-foliage leaf above the floors, 0..1.
fn patch_fullness(cells: &[PatchCell]) -> f64 {
    let (e, f) = cells.iter().fold((0.0, 0.0), |(e, f), c| (e + c.edible, f + c.full));
    if f > 0.0 { (e / f).clamp(0.0, 1.0) } else { 0.0 }
}

/// **Cover** at a crown's `fullness` (BW-COVER): the share of its larvae a searching eater
/// cannot find, `cover_full · fullness^cover_shape`, in 0..1.
pub fn cover(t: &Larva, fullness: f64) -> f64 {
    let f = if fullness.is_finite() { fullness.clamp(0.0, 1.0) } else { 0.0 };
    let k = t.cover_full.clamp(0.0, 1.0);
    if !(k > 0.0) || !(f > 0.0) {
        return 0.0;
    }
    (k * f.powf(t.cover_shape.max(0.0))).clamp(0.0, 1.0)
}

/// **The share of a host's larvae an eater can find** (BW-COVER): `1 − cover` at the host
/// crown's fullness; 1 for a vine and for a lineage with no larva table. The one place every
/// larva eater's search reads cover: the seedporter's sight and bite ([`visible`],
/// [`take_larvae`]), the colony's hunt and take ([`colony_take`], `colony::hunt_core`) and
/// the browser's accident ([`browse_larvae`]).
pub fn exposed(config: &crate::FaunaConfig, h: &HostLarvae) -> f64 {
    match config.founder(h.lineage).larva {
        Some(t) => 1.0 - cover(&t, h.crown_fullness),
        None => 1.0,
    }
}

/// A crown's fullness below which a larva eaten there counts as eaten on a thin crown
/// (`LarvaLedger::eaten_thin`). A diagnostic split, not an ecological number.
pub const THIN_CROWN: f64 = 0.5;

/// Book `count` larvae found and eaten on `host` in the cover diagnostics (BW-COVER).
fn book_found(l: &mut LarvaLedger, host: LarvaHost, fullness: f64, count: f64) {
    if let LarvaHost::Stand(_) = host
        && count > 0.0
    {
        l.eaten_crown += count;
        l.eaten_crown_fullness += count * fullness;
        if fullness < THIN_CROWN {
            l.eaten_thin += count;
        }
    }
}

/// **Into the field**: a clutch of `eggs` paid `paid`, laid on `host`. The egg's tissue is
/// what its mineral funds at the lineage's `n_tissue` (normally all of it); an unfunded
/// share and surplus mineral go to the host's litter.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lay_eggs(
    fauna: &mut crate::live::Cx<'_>,
    flora: &mut Flora,
    lineage: Founder,
    host: LarvaHost,
    site: Site,
    anchor: Option<VineFace>,
    eggs: u32,
    paid: Taken,
    mother: Option<crate::Temperament>,
) {
    let Some(t) = table(fauna, lineage) else { return };
    let n = fauna.config.founder(lineage).core.n_tissue;
    fauna.ledger_mut().larva.eggs_laid += u64::from(eggs);
    fauna.ledger_mut().larva.eggs_in.add(paid);
    let tissue = if n > 0.0 { paid.organic.min(paid.mineral / n) } else { paid.organic }.max(0.0);
    let energy = if paid.organic > 0.0 { paid.energy * tissue / paid.organic } else { 0.0 };
    let cohort = Cohort { count: f64::from(eggs), organic: tissue, mineral: n * tissue, energy, age_s: 0.0, unfed_s: 0.0, mother, dose: 0.0 };
    let excess = Taken {
        organic: (paid.organic - cohort.organic).max(0.0),
        mineral: (paid.mineral - cohort.mineral).max(0.0),
        energy: (paid.energy - cohort.energy).max(0.0),
    };
    insert_cohort(fauna, &t, lineage, host, site, anchor, cohort, || {
        let fv = flora.view();
        host_fullness(&fv, site, host, patch_cells(&t, fv.config.voxel_m))
    });
    to_litter(fauna, flora, site, excess);
}

/// The keyed stream's domain for the larva field's mother picks (BW-INHERIT).
const DOMAIN_LARVA_MOTHER: u64 = 0x1A2_7A05_B3E0_0001;

/// A host as a key for the keyed streams: a vine's id, a stand's id with the top bit set.
fn host_key(host: LarvaHost) -> u64 {
    match host {
        LarvaHost::Vine(id) => id & !(3 << 62),
        LarvaHost::Stand(id) => id | (1 << 63),
        // RS-RIMLING: a patch by its corner and species, in its own space.
        LarvaHost::Field { anchor, species } => {
            ((u64::from(anchor.x) << 40) ^ (u64::from(anchor.y) << 20) ^ u64::from(anchor.z) ^ ((species as u64) << 56)) & !(3 << 62) | (1 << 62)
        }
    }
}

/// **One mother for two merging groups of larvae** (BW-INHERIT): `b`'s with chance
/// `nb / (na + nb)`, else `a`'s — a weighted reservoir pick, so each adult's mother is one
/// real layer, chosen in proportion to her share of the larvae, never an average. A group
/// with no larvae never wins over one with some; with none on either side, `a`'s (or `b`'s,
/// when `a` has none). Keyed on `id` (the host's key), `tick` and `stream`.
pub(crate) fn pick_mother(
    a: (Option<crate::Temperament>, f64),
    b: (Option<crate::Temperament>, f64),
    id: u64,
    tick: u64,
    stream: u64,
) -> Option<crate::Temperament> {
    let w = |n: f64| if n.is_finite() { n.max(0.0) } else { 0.0 };
    let (na, nb) = (w(a.1), w(b.1));
    if a.0.is_none() {
        return b.0;
    }
    if b.0.is_none() {
        return a.0;
    }
    let total = na + nb;
    if !(total > 0.0) || nb <= 0.0 {
        return a.0;
    }
    if na <= 0.0 {
        return b.0;
    }
    let mut rng = cubarium_voxel::KeyedRng::keyed(DOMAIN_LARVA_MOTHER, id, tick, stream);
    if rng.unit() < nb / total { b.0 } else { a.0 }
}

#[allow(clippy::too_many_arguments)]
fn insert_cohort(
    fauna: &mut FaunaCore,
    t: &Larva,
    lineage: Founder,
    host: LarvaHost,
    site: Site,
    anchor: Option<VineFace>,
    cohort: Cohort,
    initial_fullness: impl FnOnce() -> f64,
) {
    let h = fauna
        .larvae
        .hosts
        .entry(host)
        .or_insert_with(|| HostLarvae { lineage, site, anchor, cohorts: Vec::new(), crown_fullness: initial_fullness() });
    if anchor.is_some() {
        h.anchor = anchor;
    }
    // The host's larvae before this insert key its merges' picks, so two layings on one host
    // in one tick draw apart (as a pool join keys on the pool's count).
    let before = h.cohorts.iter().map(|c| c.count).sum::<f64>().to_bits();
    h.cohorts.push(cohort);
    // Oldest first; merge the two oldest while there are too many.
    h.cohorts.sort_by(|a, b| b.age_s.total_cmp(&a.age_s));
    let most = t.cohorts_max.max(1) as usize;
    let tick = fauna.tick;
    let mut merge = before.rotate_left(17);
    while h.cohorts.len() > most {
        let b = h.cohorts.remove(1);
        let a = &mut h.cohorts[0];
        let n = a.count + b.count;
        a.mother = pick_mother((a.mother, a.count), (b.mother, b.count), host_key(host), tick, merge);
        merge = merge.wrapping_add(1);
        a.age_s = if n > 0.0 { (a.age_s * a.count + b.age_s * b.count) / n } else { a.age_s.max(b.age_s) };
        a.unfed_s = if n > 0.0 { (a.unfed_s * a.count + b.unfed_s * b.count) / n } else { a.unfed_s.max(b.unfed_s) };
        a.count = n;
        a.organic += b.organic;
        a.mineral += b.mineral;
        a.energy += b.energy;
        a.dose += b.dose;
    }
}

/// Larval matter to litter at `site`, booked in the field's books and on the boundary.
fn to_litter(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, site: Site, t: Taken) {
    if !(t.organic > 0.0 || t.mineral > 0.0 || t.energy > 0.0) {
        return;
    }
    fauna.ledger_mut().larva.litter_out.add(t);
    fauna.ledger_mut().book_deposit(flora, site, DepositKind::Litter, t);
}

/// Organic `o` and its energy `e` respired, booked as upkeep (`maintenance`) or digestion.
fn respire(l: &mut crate::FaunaLedger, o: f64, e: f64, maintenance: bool) {
    if !(o > 0.0) && !(e > 0.0) {
        return;
    }
    let (o, e) = (o.max(0.0), e.max(0.0));
    l.respired_out += o;
    if maintenance {
        l.respired_maintenance_out += o;
    } else {
        l.respired_digestion_out += o;
    }
    l.heat_out += e;
    l.larva.respired_out += o;
    l.larva.heat_out += e;
}

/// What the host offers this step: its leafy vine faces with their leaf, the stand, or a field
/// patch's cells of its species with their edible leaf (RS-RIMLING).
pub(crate) enum Offer {
    Vine(Vec<(VineFace, f64)>),
    Stand(Site, FaceLayer),
    Field(Plant, Vec<(Site, f64)>),
}

/// **A host as it is now** (RS-RIMLING: one reading for the young's field step and the pods'
/// feeding, [`host_now`]).
pub(crate) struct HostNow {
    /// The plant still stands: a stand with its id on its site, a vine in the cover, a patch
    /// holding any cell of its species. A host that does not drops what lives on it.
    pub(crate) exists: bool,
    /// What it offers this step; `None` for one that stands but offers no leaf (a dormant or
    /// leafless vine, or none of its leaf within the young's reach; a stand with no edible
    /// leaf; a patch cropped to its floors).
    pub(crate) offer: Option<Offer>,
    /// The leaf's mineral per unit of organic matter.
    pub(crate) mf: f64,
    /// Its litter site now: a stand's site, a vine's root, a patch's leafiest cell (or the
    /// one given, when it has none).
    pub(crate) site: Site,
    /// A vine host's anchor face now (it follows the leaf, [`Larva::vine_reach_m`]).
    pub(crate) anchor: Option<VineFace>,
    /// Its fullness for the cover ([`cover`]); `None` for a vine.
    pub(crate) fullness: Option<f64>,
}

impl HostNow {
    fn gone(site: Site, anchor: Option<VineFace>) -> HostNow {
        HostNow { exists: false, offer: None, mf: 0.0, site, anchor, fullness: None }
    }

    /// The leaf it offers in all (a stand's edible foliage read from `fv`).
    pub(crate) fn leaf(&self, fv: &FloraView<'_>) -> f64 {
        match &self.offer {
            None => 0.0,
            Some(Offer::Vine(faces)) => faces.iter().map(|(_, l)| *l).sum(),
            Some(Offer::Field(_, cells)) => cells.iter().map(|(_, l)| *l).sum(),
            Some(Offer::Stand(site, place)) => fv.stand_in(*site, *place).map_or(0.0, |s| fv.edible_foliage(s)),
        }
    }
}

/// The centre of vine face `face`, metres `(x, height, z)`.
pub(crate) fn face_centre(face: VineFace, v: f64) -> (f64, f64, f64) {
    let (dx, dy, dz) = face.dir.offset();
    (
        (f64::from(face.x) + 0.5 + 0.5 * dx as f64) * v,
        (f64::from(face.y) + 0.5 + 0.5 * dy as f64) * v,
        (f64::from(face.z) + 0.5 + 0.5 * dz as f64) * v,
    )
}

/// **The leafy faces of vine `id` within `reach` metres of face `at`** (centre to centre, the
/// world's wrapped distance; RS-RIMLING's face-local feeding), with their leaf, in face order.
/// A scan of the solid voxels in the box around `at`: no face elsewhere on the vine is read.
pub(crate) fn vine_faces_near(view: &VoxelView<'_>, fv: &FloraView<'_>, id: VineId, at: VineFace, reach: f64) -> Vec<(VineFace, f64)> {
    let mut out = Vec::new();
    let c = view.config;
    let v = c.voxel_m;
    if !(reach >= 0.0) || !reach.is_finite() || !(v > 0.0) || fv.cover.face_count() == 0 {
        return out;
    }
    let leaf_mass = fv.config.latticevine.leaf_mass;
    let ring = c.wrap_m();
    let wrap = c.wrap();
    let k = (reach / v).ceil() as i64 + 1;
    let p = face_centre(at, v);
    let (ax, ay, az) = (i64::from(at.x), i64::from(at.y), i64::from(at.z));
    // The columns: at most the world's width and depth of them, each once.
    let kx = k.min((i64::from(c.width) - 1) / 2).max(0);
    let kz = k.min((i64::from(c.depth) - 1) / 2).max(0);
    for y in (ay - k).max(0)..=(ay + k).min(i64::from(c.height) - 1) {
        for dz in -kz..=kz {
            let Some(z) = wrap.z(az + dz) else { continue };
            for dx in -kx..=kx {
                let x = i64::from(wrap.x(ax + dx));
                if !view.is_solid(x, y as u32, z) {
                    continue;
                }
                for dir in cubarium_voxel_flora::FaceDir::ALL {
                    let face = VineFace::new(x as u32, y as u32, z, dir);
                    let Some(cf) = fv.cover.face(face) else { continue };
                    if cf.owner != id || !(cf.leafiness > 0.0) {
                        continue;
                    }
                    let q = face_centre(face, v);
                    let d2 = ring.dist2((p.0, p.2), (q.0, q.2)) + (q.1 - p.1) * (q.1 - p.1);
                    if d2 <= reach * reach + 1e-12 {
                        out.push((face, cf.leafiness * leaf_mass));
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// [`vine_faces_near`] read from `faces`, vine `id`'s covered faces (BIRTH-HITCHES:
/// [`crate::pods::VineFaces`]), not from the voxels round `at`: each face kept that the box scan
/// would find (its voxel in the box and solid, the face covered by `id` with leaf, within
/// `reach`), so the same faces with the same leaf, in face order.
pub(crate) fn vine_faces_near_of(view: &VoxelView<'_>, fv: &FloraView<'_>, id: VineId, at: VineFace, reach: f64, faces: &[VineFace]) -> Vec<(VineFace, f64)> {
    let mut out = Vec::new();
    let c = view.config;
    let v = c.voxel_m;
    if !(reach >= 0.0) || !reach.is_finite() || !(v > 0.0) || fv.cover.face_count() == 0 {
        return out;
    }
    let leaf_mass = fv.config.latticevine.leaf_mass;
    let ring = c.wrap_m();
    let wrap = c.wrap();
    let k = (reach / v).ceil() as i64 + 1;
    let p = face_centre(at, v);
    let (ax, ay, az) = (i64::from(at.x), i64::from(at.y), i64::from(at.z));
    let kx = k.min((i64::from(c.width) - 1) / 2).max(0);
    let kz = k.min((i64::from(c.depth) - 1) / 2).max(0);
    let ys = (ay - k).max(0)..=(ay + k).min(i64::from(c.height) - 1);
    for &face in faces {
        // The box scan's voxel loops, as membership tests.
        if !ys.contains(&i64::from(face.y))
            || !(-kz..=kz).any(|dz| wrap.z(az + dz) == Some(face.z))
            || !(-kx..=kx).any(|dx| wrap.x(ax + dx) == face.x)
            || !view.is_solid(i64::from(face.x), face.y, face.z)
        {
            continue;
        }
        let Some(cf) = fv.cover.face(face) else { continue };
        if cf.owner != id || !(cf.leafiness > 0.0) {
            continue;
        }
        let q = face_centre(face, v);
        let d2 = ring.dist2((p.0, p.2), (q.0, q.2)) + (q.1 - p.1) * (q.1 - p.1);
        if d2 <= reach * reach + 1e-12 {
            out.push((face, cf.leafiness * leaf_mass));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// **What host `key` of table `t`'s young is now** (RS-RIMLING; [`HostNow`]). `site` and
/// `anchor` are what the caller last knew; `whole_vine` a vine host's leafy faces with their
/// leaf when the table feeds on the whole vine ([`Larva::vine_reach_m`] 0, read in one pass by
/// the field step), else unread.
pub(crate) fn host_now(
    t: &Larva,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    key: LarvaHost,
    site: Site,
    anchor: Option<VineFace>,
    whole_vine: Option<&[(VineFace, f64)]>,
) -> HostNow {
    match key {
        LarvaHost::Stand(id) => match host_stand(fv, site, id) {
            None => HostNow::gone(site, anchor),
            Some(s) => {
                let fullness = Some(crown_fullness(fv, s));
                if hosts_stand(t, fv, s) {
                    let mat = s.material();
                    let mf = if mat > 0.0 { s.mineral / mat } else { 0.0 };
                    HostNow { exists: true, offer: Some(Offer::Stand(s.site, s.place)), mf, site: s.site, anchor, fullness }
                } else {
                    HostNow { exists: true, offer: None, mf: 0.0, site: s.site, anchor, fullness }
                }
            }
        },
        LarvaHost::Vine(id) => match fv.cover.vine(id) {
            None => HostNow::gone(site, anchor),
            Some(vine) => {
                let mf = fv.config.latticevine.mineral_fraction;
                let mut now = HostNow { exists: true, offer: None, mf, site: vine.root, anchor, fullness: None };
                if vine.dormant {
                    return now;
                }
                let leafiest = |faces: &[(VineFace, f64)]| faces.iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))).map(|(f, _)| *f);
                if t.vine_reach_m > 0.0 {
                    // Face-local: the leafy faces near the anchor, and the anchor follows the
                    // leafiest of them. With no anchor yet, the vine's leafiest face.
                    let at = match anchor {
                        Some(a) => a,
                        None => {
                            let all: Vec<(VineFace, f64)> = fv
                                .cover
                                .faces_of(id)
                                .iter()
                                .filter(|f| f.leafiness > 0.0)
                                .map(|f| (f.face, f.leafiness * fv.config.latticevine.leaf_mass))
                                .collect();
                            match leafiest(&all) {
                                Some(f) => f,
                                None => return now,
                            }
                        }
                    };
                    let near = vine_faces_near(view, fv, id, at, t.vine_reach_m);
                    now.anchor = Some(leafiest(&near).unwrap_or(at));
                    if !near.is_empty() {
                        now.offer = Some(Offer::Vine(near));
                    }
                } else {
                    let faces = whole_vine.unwrap_or(&[]);
                    if !faces.is_empty() {
                        if anchor.is_none_or(|a| !faces.iter().any(|(f, _)| *f == a)) {
                            now.anchor = leafiest(faces);
                        }
                        now.offer = Some(Offer::Vine(faces.to_vec()));
                    }
                }
                now
            }
        },
        LarvaHost::Field { anchor: corner, species } => {
            let cells = patch_cells_of(fv, corner, species, patch_cells(t, view.config.voxel_m));
            if cells.is_empty() {
                return HostNow::gone(site, anchor);
            }
            let fullness = Some(patch_fullness(&cells));
            let (m, o) = cells.iter().fold((0.0, 0.0), |(m, o), c| (m + c.mineral, o + c.organic));
            let mf = if o > 0.0 { m / o } else { 0.0 };
            let leafy: Vec<(Site, f64)> = cells.iter().filter(|c| c.edible > 0.0).map(|c| (c.site, c.edible)).collect();
            let at = leafy.iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))).map_or(site, |c| c.0);
            let offer = (!leafy.is_empty()).then_some(Offer::Field(species, leafy));
            HostNow { exists: true, offer, mf, site: at, anchor, fullness }
        }
    }
}

/// A host's class for the books: 0 a stand, 1 a vine, 2 a field patch.
pub(crate) fn host_class(key: LarvaHost) -> usize {
    match key {
        LarvaHost::Stand(_) => 0,
        LarvaHost::Vine(_) => 1,
        LarvaHost::Field { .. } => 2,
    }
}

/// **The field's tick** (inside [`crate::step`]'s reproduction, births on): on each larva
/// lineage's clock, every host's deaths, growth and emergence. Emerged adults go into
/// `newborns` (a counted lineage's go into pods, [`crate::pods`]).
pub(crate) fn step_field(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora, newborns: &mut Vec<Animal>) {
    if fauna.larvae.hosts.is_empty() {
        return;
    }
    // RS-RIMLING: which lineages are due, read before any host key is collected, so a tick with
    // none due costs a lookup per lineage (TICK-TAILS: on the larva clock's own phase,
    // `cubarium_voxel::cadence::LARVA`).
    let mut due = [false; Founder::COUNT];
    let mut whole = [false; Founder::COUNT];
    for f in Founder::ALL {
        if let Some(t) = fauna.config.founder(f).larva {
            due[f.index()] =
                cubarium_voxel::cadence::on_phase(fauna.tick, cubarium_voxel::ticks_at_least_one(t.step_s.max(DT)), cubarium_voxel::cadence::LARVA);
            whole[f.index()] = !(t.vine_reach_m > 0.0);
        }
    }
    if !due.iter().any(|d| *d) {
        return;
    }
    let keys: Vec<LarvaHost> =
        fauna.larvae.hosts.iter().filter(|(_, h)| due[h.lineage.index()]).map(|(k, _)| *k).collect();
    // Each whole-vine host's leafy faces, in one pass over the cover (only when one is due).
    // TICK-TAIL: a hash map, as the pass looks a vine up for every leafy face and the hosts read
    // their own list by id (each list is put in face order below; nothing walks the map in
    // order). A face-local table reads only the faces near its anchor ([`host_now`]).
    #[cfg(feature = "profile")]
    let _spot = cubarium_voxel::profile::spot::start("larva.vine_faces");
    let mut vine_faces: rustc_hash::FxHashMap<VineId, Vec<(VineFace, f64)>> = rustc_hash::FxHashMap::default();
    for k in &keys {
        if let LarvaHost::Vine(id) = k
            && fauna.larvae.hosts.get(k).is_some_and(|h| whole[h.lineage.index()])
        {
            vine_faces.entry(*id).or_default();
        }
    }
    if !vine_faces.is_empty() {
        let leaf_mass = flora.config().latticevine.leaf_mass;
        let fv = flora.view();
        for f in fv.cover.iter() {
            if f.leafiness > 0.0
                && let Some(list) = vine_faces.get_mut(&f.owner)
            {
                list.push((f.face, f.leafiness * leaf_mass));
            }
        }
        for list in vine_faces.values_mut() {
            list.sort_by(|a, b| a.0.cmp(&b.0));
        }
    }
    #[cfg(feature = "profile")]
    drop(_spot);
    // BW-CYCLE crowding: each lineage's larvae per m² of floor, counted once before any host
    // steps, so the order hosts step in does not matter.
    let floor_m2 = f64::from(view.config.width) * f64::from(view.config.depth) * view.config.voxel_m * view.config.voxel_m;
    let mut density = [0.0; Founder::COUNT];
    if floor_m2 > 0.0 {
        for h in fauna.larvae.hosts.values() {
            density[h.lineage.index()] += h.count() / floor_m2;
        }
    }
    cubarium_voxel::voxel_seq!(spots, "larva.hosts");
    for key in keys {
        let Some(lineage) = fauna.larvae.hosts.get(&key).map(|h| h.lineage) else { continue };
        step_host(fauna, view, flora, key, &vine_faces, density[lineage.index()], newborns);
    }
}

/// The larval death rate, per second, at `density` larvae per m² of floor: the background
/// rate plus crowding (BW-CYCLE), linear in the density.
pub(crate) fn death_rate(t: &Larva, density: f64) -> f64 {
    let crowd = if t.crowd_per_m2 > 0.0 { t.crowd_death_per_s.max(0.0) * density.max(0.0) / t.crowd_per_m2 } else { 0.0 };
    t.death_per_s.max(0.0) + crowd
}

fn step_host(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    key: LarvaHost,
    vine_faces: &rustc_hash::FxHashMap<VineId, Vec<(VineFace, f64)>>,
    density: f64,
    newborns: &mut Vec<Animal>,
) {
    let Some(mut host) = fauna.larvae.hosts.remove(&key) else { return };
    let lineage = host.lineage;
    let Some(t) = table(fauna, lineage) else {
        // A lineage that lost its table drops its larvae.
        drop_host(fauna, flora, host);
        return;
    };
    let phys = *fauna.config.founder(lineage);
    let sc = phys.core;
    let dt = cubarium_voxel::ticks_at_least_one(t.step_s.max(DT)) as f64 * DT;
    if phys.counted() {
        // RS-RIMLING: the cost counter, hosts the field steps for the rimling.
        fauna.ledger_mut().rimling.work_young_hosts += 1;
    }
    // The host, and what it offers. A host that no longer exists drops its larvae; one that
    // stands but offers no leaf this step (a dormant or leafless vine, a vaulttree with no
    // edible leaf) keeps them, unfed (LARVA-FIX).
    let (exists, offer, mf) = {
        let fv = flora.view();
        let whole = match key {
            LarvaHost::Vine(id) => vine_faces.get(&id).map(Vec::as_slice),
            _ => None,
        };
        let now = host_now(&t, view, &fv, key, host.site, host.anchor, whole);
        if now.exists {
            host.site = now.site;
            host.anchor = now.anchor;
            if let Some(f) = now.fullness {
                host.crown_fullness = f;
            }
        }
        (now.exists, now.offer, now.mf)
    };
    if !exists {
        drop_host(fauna, flora, host);
        return;
    }
    let site = host.site;
    let mut litter = Taken::default();
    let add = |l: &mut Taken, t: Taken| {
        l.organic += t.organic;
        l.mineral += t.mineral;
        l.energy += t.energy;
    };
    // 1. Background and crowding deaths.
    let p = 1.0 - (-death_rate(&t, density) * dt).exp();
    for c in &mut host.cohorts {
        if p > 0.0 {
            let (n, dead) = c.take_share(p);
            fauna.ledger_mut().larva.died_background += n;
            add(&mut litter, dead);
        }
        c.age_s += dt;
    }
    // 2. Growth: each hatched cohort's want, then one take of leaf for the host.
    let inc = sc.reproduction.incubation_s.max(0.0);
    let egg = sc.reproduction.egg_organic;
    let (emerge_body, target) = emerge_size(fauna, lineage).unwrap_or((sc.body_max, sc.body_max));
    let r = growth_rate(&t, egg, target);
    let n = sc.n_tissue;
    let y = t.foliage_yield.clamp(0.0, 1.0);
    // (grow, upkeep) per cohort.
    let wants: Vec<(f64, f64)> = host
        .cohorts
        .iter()
        .map(|c| {
            let grown = (c.age_s - inc).clamp(0.0, dt);
            if !(c.count > 0.0) || !(grown > 0.0) {
                return (0.0, 0.0);
            }
            let room = (c.count * target - c.organic).max(0.0);
            let g = (c.organic * ((r * grown).exp() - 1.0)).min(room).max(0.0);
            let u = c.organic * sc.maintenance_per_s.max(0.0) * grown;
            (g, u)
        })
        .collect();
    let leaf_for = |g: f64, u: f64| {
        let by_yield = if y > 0.0 { (g + u) / y } else { 0.0 };
        let by_mineral = if mf > 0.0 && n > 0.0 { g * n / mf } else if g > 0.0 { f64::INFINITY } else { 0.0 };
        by_yield.max(by_mineral)
    };
    let demand: Vec<f64> = wants.iter().map(|&(g, u)| leaf_for(g, u)).collect();
    let total: f64 = demand.iter().filter(|d| d.is_finite()).sum();
    let leaf = match &offer {
        Some(o) if total > 0.0 => take_leaf(flora, o, total),
        _ => Taken::default(),
    };
    if leaf.organic > 0.0 && !matches!(key, LarvaHost::Vine(_)) {
        let fv = flora.view();
        host.crown_fullness = host_fullness(&fv, site, key, patch_cells(&t, fv.config.voxel_m));
    }
    if leaf.organic > 0.0 || leaf.mineral > 0.0 {
        let l = fauna.ledger_mut();
        l.eaten_organic_in += leaf.organic;
        l.eaten_mineral_in += leaf.mineral;
        l.eaten_energy_in += leaf.energy;
        l.eaten_by_food[Food::Foliage.index()] += leaf.organic;
        l.larva.leaf_in.add(leaf);
        match key {
            LarvaHost::Vine(_) => l.larva.leaf_vine += leaf.organic,
            LarvaHost::Stand(_) => l.larva.leaf_vaulttree += leaf.organic,
            LarvaHost::Field { .. } => l.larva.leaf_field += leaf.organic,
        }
        if phys.counted() {
            l.rimling.young_leaf[host_class(key)] += leaf.organic;
        }
    }
    for (k, c) in host.cohorts.iter_mut().enumerate() {
        let (g, u) = wants[k];
        if !(g > 0.0) && !(u > 0.0) {
            continue;
        }
        let share = if total > 0.0 && demand[k].is_finite() { demand[k] / total } else { 0.0 };
        let (o, m, e) = (leaf.organic * share, leaf.mineral * share, leaf.energy * share);
        let absorbed = y * o;
        let paid = u.min(absorbed);
        let built = g.min(absorbed - paid).min(if n > 0.0 { m / n } else { f64::INFINITY }).max(0.0);
        let digest = (absorbed - paid - built).max(0.0);
        let per = |x: f64| if o > 0.0 { e * x / o } else { 0.0 };
        let (e_built, e_paid, e_digest) = (per(built), per(paid), per(digest));
        c.organic += built;
        c.mineral += n * built;
        c.energy += e_built;
        respire(fauna.ledger_mut(), paid, e_paid, true);
        respire(fauna.ledger_mut(), digest, e_digest, false);
        add(
            &mut litter,
            Taken {
                organic: (o - absorbed).max(0.0),
                mineral: (m - n * built).max(0.0),
                energy: (e - e_built - e_paid - e_digest).max(0.0),
            },
        );
        // Upkeep the leaf did not pay comes off the tissue; its mineral is excreted.
        let short = (u - paid).max(0.0);
        if short > 0.0 {
            if short >= c.organic {
                let (dead, all) = c.take_share(1.0);
                fauna.ledger_mut().larva.died_starved += dead;
                respire(fauna.ledger_mut(), all.organic, all.energy, true);
                add(&mut litter, Taken { organic: 0.0, mineral: all.mineral, energy: 0.0 });
            } else {
                let f = short / c.organic;
                let e_s = c.energy * f;
                let m_s = c.mineral * f;
                c.organic -= short;
                c.energy -= e_s;
                c.mineral -= m_s;
                respire(fauna.ledger_mut(), short, e_s, true);
                add(&mut litter, Taken { organic: 0.0, mineral: m_s, energy: 0.0 });
            }
        }
        // The starvation clock: run by the unpaid share of the upkeep, reset by a step
        // that pays it in full; at `starve_s` the cohort dies, its tissue to litter.
        if c.count > 0.0 && u > 0.0 {
            if short > 0.0 {
                c.unfed_s += dt * (short / u).min(1.0);
            } else {
                c.unfed_s = 0.0;
            }
            if c.unfed_s >= t.starve_s.max(0.0) - 1e-9 && short > 0.0 {
                let (dead, all) = c.take_share(1.0);
                fauna.ledger_mut().larva.died_starved += dead;
                add(&mut litter, all);
            }
        }
    }
    // 3. Emergence.
    let is_ready = |c: &Cohort| c.count > 0.0 && c.age_s >= inc && c.body() >= target * (1.0 - 1e-9);
    if phys.counted() {
        // RS-RIMLING: a counted lineage's ready young at this host, together; their whole heads
        // leave as one pod here ([`crate::pods::emerge`]) and the fraction of a head stays at
        // the host, ready, for the next step.
        let mut ready: Option<Cohort> = None;
        let mut k = 0;
        while k < host.cohorts.len() {
            if !is_ready(&host.cohorts[k]) {
                k += 1;
                continue;
            }
            let c = host.cohorts.remove(k);
            ready = Some(match ready {
                None => Cohort { mother: None, ..c },
                Some(r) => Cohort {
                    count: r.count + c.count,
                    organic: r.organic + c.organic,
                    mineral: r.mineral + c.mineral,
                    energy: r.energy + c.energy,
                    age_s: r.age_s.max(c.age_s),
                    unfed_s: r.unfed_s.min(c.unfed_s),
                    mother: None,
                    dose: r.dose + c.dose,
                },
            });
        }
        if let Some(mut r) = ready {
            let heads = (r.count + 1e-9).floor();
            if heads >= 1.0 && heads <= f64::from(u32::MAX) {
                let share = (heads / r.count).min(1.0);
                let dose = r.dose * share;
                let (_, parcel) = r.take_share(share);
                let fv = flora.view();
                crate::pods::emerge(fauna, view, &fv, lineage, key, (site, host.anchor), heads as u32, parcel, dose);
                let l = fauna.ledger_mut();
                l.larva.emerged += heads as u64;
                l.larva.emerged_out.add(parcel);
            }
            if r.count > 1e-9 && r.organic > 0.0 {
                host.cohorts.push(r);
            } else {
                add(&mut litter, Taken { organic: r.organic.max(0.0), mineral: r.mineral.max(0.0), energy: r.energy.max(0.0) });
            }
        }
    } else {
        // A ready cohort joins its lineage's pool of ready larvae (LARVA-FIX), and each whole
        // larva the pool then holds emerges here, at the host that completed it, with a pool
        // larva's share of tissue, mineral and energy.
        let mut k = 0;
        while k < host.cohorts.len() {
            let c = host.cohorts[k];
            if !is_ready(&c) {
                k += 1;
                continue;
            }
            host.cohorts.remove(k);
            {
                let tick = fauna.tick;
                let pool = fauna.larvae.pool_mut(lineage);
                // The stream is the pool's count before, so two joins in one tick draw apart.
                pool.mother =
                    pick_mother((pool.mother, pool.count), (c.mother, c.count), host_key(key), tick, 1 + pool.count.to_bits());
                pool.count += c.count;
                pool.organic += c.organic;
                pool.mineral += c.mineral;
                pool.energy += c.energy;
            }
            loop {
                let pool = fauna.larvae.pool_mut(lineage);
                if pool.count < 1.0 - 1e-9 {
                    break;
                }
                let share = if pool.count > 1.0 { 1.0 / pool.count } else { 1.0 };
                let mother = pool.mother;
                let parcel = pool.take_share(share);
                let adult =
                    emerge(fauna, view, &flora.view(), lineage, key, &host, emerge_body.min(parcel.organic), parcel, mother);
                fauna.ledger_mut().larva.emerged += 1;
                fauna.ledger_mut().larva.emerged_out.add(parcel);
                newborns.push(adult);
            }
        }
    }
    // Spent cohorts leave their dust to litter.
    host.cohorts.retain(|c| {
        let keep = c.count > 1e-9 && c.organic > 0.0;
        if !keep {
            add(&mut litter, Taken { organic: c.organic.max(0.0), mineral: c.mineral.max(0.0), energy: c.energy.max(0.0) });
        }
        keep
    });
    to_litter(fauna, flora, site, litter);
    if !host.cohorts.is_empty() {
        fauna.larvae.hosts.insert(key, host);
    }
}

/// A host's whole field to litter (its plant gone).
fn drop_host(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, host: HostLarvae) {
    let mut all = Taken::default();
    for c in &host.cohorts {
        fauna.ledger_mut().larva.died_host += c.count;
        all.organic += c.organic;
        all.mineral += c.mineral;
        all.energy += c.energy;
    }
    to_litter(fauna, flora, host.site, all);
}

/// Up to `want` of leaf off the host: a stand's foliage (lowest layer first, no browse
/// defence raised: [`Flora::take_foliage_by_insects`]), a vine's leafy faces in proportion to
/// their leaf ([`Flora::crop`]), or a field patch's cells in proportion to their edible leaf
/// ([`Flora::take_field_foliage_by_insects`], RS-RIMLING: no defence raised either).
pub(crate) fn take_leaf(flora: &mut Flora, offer: &Offer, want: f64) -> Taken {
    let mut got = Taken::default();
    let mut add = |t: Taken| {
        got.organic += t.organic;
        got.mineral += t.mineral;
        got.energy += t.energy;
    };
    match offer {
        Offer::Stand(site, place) => {
            if let Some(t) = flora.take_foliage_by_insects_in(*site, *place, want) {
                add(t.taken);
            }
        }
        Offer::Vine(faces) => {
            let sum: f64 = faces.iter().map(|(_, l)| *l).sum();
            if sum > 0.0 {
                for (face, l) in faces {
                    if let Some(t) = flora.crop(*face, want * l / sum) {
                        add(t);
                    }
                }
            }
        }
        Offer::Field(species, cells) => {
            let sum: f64 = cells.iter().map(|(_, l)| *l).sum();
            if sum > 0.0 {
                for (site, l) in cells {
                    if let Some(t) = flora.take_field_foliage_by_insects(*site, *species, want * l / sum) {
                        add(t);
                    }
                }
            }
        }
    }
    got
}

/// One emerging adult: on its vine where it clings ([`crate::flight::vine_cling`]),
/// flying in the crown of its vaulttree, else perched on the face below; off a cling, at the
/// nearest pose clear of the rock ([`crate::flight::clear_pose`]).
#[allow(clippy::too_many_arguments)]
fn emerge(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    lineage: Founder,
    key: LarvaHost,
    host: &HostLarvae,
    body: f64,
    parcel: Taken,
    mother: Option<crate::Temperament>,
) -> Animal {
    let phys = *fauna.config.founder(lineage);
    let v = view.config.voxel_m;
    let lifespan = phys.core.lifespan_median_s;
    let mut site = host.site;
    let mut pose = crate::Pose::at_site(site, v);
    let mut cling = None;
    let mut aloft = false;
    match key {
        LarvaHost::Vine(_) => {
            if let (Some(face), Some(flight)) = (host.anchor, phys.flight)
                && let Some((p, under)) = crate::flight::vine_cling(view, &phys, &flight, body, face)
            {
                site = under;
                pose = p;
                cling = Some(face);
            }
        }
        // RS-RIMLING: a patch's adults (a counted lineage's) never emerge as bodies.
        LarvaHost::Field { .. } => {}
        LarvaHost::Stand(id) => {
            if let (Some(s), Some(flight)) = (host_stand(fv, host.site, id), phys.flight)
                && let Some((low, _)) = crown_band(fv, s)
            {
                let (x, z) = ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v);
                let ground = crate::surface_m(s.site.y, v);
                let h = phys.body_at(body).height_m;
                let y = low.min(ground + flight.band_max_m - h).max(ground);
                pose = crate::Pose { x, z, y_m: y, heading_rad: 0.0 };
                site = s.site;
                aloft = y > ground + crate::flight::EPS;
            }
        }
    }
    // STILL-REST: clear of the rock, none lower ([`crate::flight::clear_pose`]); a cling is
    // placed already.
    if cling.is_none()
        && let Some(flight) = phys.flight
        && let Some(p) = crate::flight::clear_pose(view, &phys, &flight, body, pose, false)
        && p != pose
    {
        if let Some(below) = crate::flight::support_below(view, p.x, p.z, p.y_m) {
            site = below;
            aloft = p.y_m > crate::surface_m(below.y, v) + crate::flight::EPS;
        }
        pose = p;
    }
    let mut a = crate::step::newborn(fauna, (crate::Species::Frondgrazer, Some(lineage)), (site, pose), body, parcel, lifespan, mother);
    if let Some(face) = cling {
        a.mobility.mode = crate::MobilityMode::Perched;
        a.mobility.perch = Some(crate::Perch { kind: crate::PerchKind::VineFace, anchor: crate::PerchAnchor::Vine(face) });
    } else if aloft {
        a.mobility.mode = crate::MobilityMode::Fly;
    }
    a
}

/// **A colony's take** (colony plan §3, §12.8): `fraction` of every cohort on `host`, eggs
/// included, pro rata in all three currencies; booked `eaten_colony` and `eaten_colony_out`.
/// `None` when the host holds nothing.
///
/// The caller (the colony phase, [`crate::colony::step`]) owns what comes back: it is
/// larval tissue leaving the field inside this layer, so nothing crosses a boundary here.
pub(crate) fn colony_take(fauna: &mut crate::live::Cx<'_>, host: LarvaHost, fraction: f64) -> Option<Taken> {
    let core: &mut FaunaCore = fauna;
    let h = core.larvae.hosts.get(&host)?;
    // Only the larvae it finds (BW-COVER).
    let fullness = h.crown_fullness;
    let f = fraction.clamp(0.0, 1.0) * exposed(&core.config, h);
    if !(f > 0.0) {
        return None;
    }
    let h = fauna.larvae.hosts.get_mut(&host)?;
    let rimling = h.lineage == Founder::Rimling;
    let mut got = Taken::default();
    let mut count = 0.0;
    for c in &mut h.cohorts {
        let (n, t) = c.take_share(f);
        count += n;
        got.organic += t.organic;
        got.mineral += t.mineral;
        got.energy += t.energy;
    }
    h.cohorts.retain(|c| c.count > 1e-12 && c.organic > 0.0);
    if h.cohorts.is_empty() {
        fauna.larvae.hosts.remove(&host);
    }
    if !(got.organic > 0.0 || got.mineral > 0.0 || got.energy > 0.0) {
        return None;
    }
    let ledger = fauna.ledger_mut();
    if rimling {
        ledger.rimling.young_caught[crate::pods::CAUGHT_COLONY].add(count, got);
    }
    let l = &mut ledger.larva;
    l.eaten_colony += count;
    l.eaten_colony_out.add(got);
    book_found(l, host, fullness, count);
    Some(got)
}

/// **A seedporter's bite of larvae** (LARVA §4): up to `want` organic of `host`'s hatched
/// larvae, oldest cohort first (the youngest last), each larva whole in count terms: the
/// count falls by what was taken over the cohort's body. Booked in the field's books; the
/// caller swallows it as [`Food::Larva`].
pub(crate) fn take_larvae(fauna: &mut crate::live::Cx<'_>, host: LarvaHost, want: f64) -> Option<(Taken, f64)> {
    // The larva field and the ledger only: no body is read.
    let core: &mut FaunaCore = fauna;
    if !(want > 0.0) {
        return None;
    }
    let e = exposed(&core.config, core.larvae.hosts.get(&host)?);
    let h = core.larvae.hosts.get_mut(&host)?;
    let fullness = h.crown_fullness;
    let inc = core.config.founder(h.lineage).core.reproduction.incubation_s;
    h.cohorts.sort_by(|a, b| b.age_s.total_cmp(&a.age_s));
    let rimling = h.lineage == Founder::Rimling;
    let mut got = Taken::default();
    let mut count = 0.0;
    // Only the hatched larvae it can find (BW-COVER): the bite takes no more than those.
    let mut left = want.min(e * h.hatched(inc).1);
    for c in h.cohorts.iter_mut().filter(|c| c.age_s >= inc && c.organic > 0.0) {
        if !(left > 0.0) {
            break;
        }
        let share = (left / c.organic).min(1.0);
        let (n, t) = c.take_share(share);
        count += n;
        got.organic += t.organic;
        got.mineral += t.mineral;
        got.energy += t.energy;
        left -= t.organic;
    }
    h.cohorts.retain(|c| c.count > 0.0 && c.organic > 0.0);
    if h.cohorts.is_empty() {
        core.larvae.hosts.remove(&host);
    }
    if !(got.organic > 0.0) {
        return None;
    }
    let ledger = fauna.ledger_mut();
    if rimling {
        ledger.rimling.young_caught[crate::pods::CAUGHT_SEEDPORTER].add(count, got);
    }
    let l = &mut ledger.larva;
    l.eaten_seedporter += count;
    l.eaten_seedporter_out.add(got);
    book_found(l, host, fullness, count);
    Some((got, count))
}

/// **A browser's accident** (LARVA §4, decision 4 "b+c"): a bite that took `fraction` of a
/// vaulttree host's edible foliage takes that fraction of every cohort on it, eggs too.
/// What they carried, for the caller to add to the bite; `None` for no larvae.
pub(crate) fn browse_larvae(fauna: &mut crate::live::Cx<'_>, stand_id: u64, fraction: f64) -> Option<Taken> {
    let key = LarvaHost::Stand(stand_id);
    let core: &mut FaunaCore = fauna;
    let h = core.larvae.hosts.get(&key)?;
    // Only the larvae on the leaves it reaches, outside the cover (BW-COVER).
    let fullness = h.crown_fullness;
    let f = fraction.clamp(0.0, 1.0) * exposed(&core.config, h);
    if !(f > 0.0) {
        return None;
    }
    let h = fauna.larvae.hosts.get_mut(&key)?;
    let rimling = h.lineage == Founder::Rimling;
    let mut got = Taken::default();
    let mut count = 0.0;
    for c in &mut h.cohorts {
        let (n, t) = c.take_share(f);
        count += n;
        got.organic += t.organic;
        got.mineral += t.mineral;
        got.energy += t.energy;
    }
    h.cohorts.retain(|c| c.count > 1e-12 && c.organic > 0.0);
    if h.cohorts.is_empty() {
        fauna.larvae.hosts.remove(&key);
    }
    let ledger = fauna.ledger_mut();
    if rimling {
        ledger.rimling.young_caught[crate::pods::CAUGHT_BROWSER].add(count, got);
    }
    let l = &mut ledger.larva;
    l.eaten_browser += count;
    l.eaten_browser_out.add(got);
    book_found(l, key, fullness, count);
    (got.organic > 0.0).then_some(got)
}

/// Visible larvae on `host` for an eater: `(hatched count, their tissue)` outside the host
/// crown's cover ([`exposed`], BW-COVER), `None` under the lineage's `visible_count`.
pub(crate) fn visible(fauna: &(impl crate::live::AsSee + ?Sized), host: LarvaHost) -> Option<(f64, f64)> {
    let fauna = &fauna.see();
    let h = fauna.larvae.hosts.get(&host)?;
    let t = table(fauna, h.lineage)?;
    let inc = fauna.config.founder(h.lineage).core.reproduction.incubation_s;
    let e = 1.0 - cover(&t, h.crown_fullness);
    let (n, o) = h.hatched(inc);
    let (n, o) = (n * e, o * e);
    (n >= t.visible_count && o > 0.0).then_some((n, o))
}

/// **A clutch's host kind** (LARVA §3): a keyed draw per clutch, stable while the body
/// carries it (keyed on what it has given so far). `true`: a vaulttree first.
pub(crate) fn draws_vaulttree(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, seed: u64, share: f64) -> bool {
    let fauna = &fauna.see();
    const DOMAIN_LARVA_HOST: u64 = 0x1A2_7A05;
    let a = &fauna.animals[i];
    if share >= 1.0 {
        return true;
    }
    if share <= 0.0 {
        return false;
    }
    let mut rng = crate::step::Rng::keyed(DOMAIN_LARVA_HOST, seed, a.id, a.reproduction.given.to_bits());
    rng.unit() < share
}

/// **Founding cohorts** (LARVA §3; LARVA-FIX): the [`Larva::founding_hosts`] hosts that
/// offer the most leaf now (a non-dormant vine's leafy faces, a crowned vaulttree's edible
/// foliage; nearer the lineage's living bodies first among equals) each take
/// [`Larva::cohorts_max`] cohorts, sized in proportion to the host's leaf (a seedling vine
/// cannot feed what a crown can), at ages staggered over the time to emergence and sized at
/// the background death rate so ~`founding_emerge_per_h` adults emerge each hour. Each host's
/// cohorts sit at the midpoint of its share of the leaf, so the emergence stream is even.
/// Introduced matter, booked `introduced_*`. How many larvae.
pub(crate) fn found(fauna: &mut crate::live::Apply<'_>, animals: &[Animal], view: &VoxelView<'_>, flora: &Flora, lineage: Founder) -> f64 {
    let Some(t) = fauna.config.founder(lineage).larva else { return 0.0 };
    let sc = fauna.config.founder(lineage).core;
    let Some((_, target)) = emerge_size_in(&fauna.config, lineage) else { return 0.0 };
    let egg = sc.reproduction.egg_organic;
    let inc = sc.reproduction.incubation_s.max(0.0);
    let r = growth_rate(&t, egg, target);
    if !(r > 0.0) || !(t.founding_emerge_per_h > 0.0) || t.founding_hosts == 0 {
        return 0.0;
    }
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let bodies: Vec<(f64, f64)> =
        animals.iter().filter(|a| a.founder == Some(lineage)).map(|a| (a.pose.x, a.pose.z)).collect();
    if bodies.is_empty() {
        return 0.0;
    }
    let near = |x: f64, z: f64| {
        bodies
            .iter()
            .map(|&(bx, bz)| {
                let (dx, dz) = ring.delta((bx, bz), (x, z));
                dx.hypot(dz)
            })
            .fold(f64::INFINITY, f64::min)
    };
    let fv = flora.view();
    let leaf_mass = flora.config().latticevine.leaf_mass;
    // (leaf offered, distance, host, site, anchor)
    let mut cands: Vec<(f64, f64, LarvaHost, Site, Option<VineFace>)> = Vec::new();
    if t.vaulttree_share > 0.0 {
        for s in fv.stands.iter().filter(|s| stand_hosts(&fv, s)) {
            let d = near((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v);
            cands.push((fv.edible_foliage(s), d, LarvaHost::Stand(s.id), s.site, None));
        }
    }
    if t.vaulttree_share < 1.0 {
        // Per vine: its leaf, and its nearest leafy face.
        let mut vines: BTreeMap<VineId, (f64, f64, VineFace)> = BTreeMap::new();
        for f in fv.cover.iter().filter(|f| f.leafiness > 0.0) {
            if fv.cover.vine(f.owner).is_none_or(|vn| vn.dormant) {
                continue;
            }
            let d = near((f64::from(f.face.x) + 0.5) * v, (f64::from(f.face.z) + 0.5) * v);
            let e = vines.entry(f.owner).or_insert((0.0, d, f.face));
            e.0 += f.leafiness * leaf_mass;
            if d < e.1 || (d == e.1 && f.face < e.2) {
                e.1 = d;
                e.2 = f.face;
            }
        }
        for (id, (leaf, d, face)) in vines {
            if let Some(vn) = fv.cover.vine(id) {
                cands.push((leaf, d, LarvaHost::Vine(id), vn.root, Some(face)));
            }
        }
    }
    cands.retain(|c| c.0 > 0.0 && c.0.is_finite());
    cands.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    cands.truncate(t.founding_hosts as usize);
    let leaf_total: f64 = cands.iter().map(|c| c.0).sum();
    if cands.is_empty() || !(leaf_total > 0.0) {
        return 0.0;
    }
    let k = t.cohorts_max.max(1) as usize;
    let to_emerge = inc + t.period_s;
    // Survivors per round of cohorts (one per host), every host together.
    let per_round = t.founding_emerge_per_h * (to_emerge / 3600.0) / k as f64;
    let mut larvae = 0.0;
    let mut added = Taken::default();
    let mut before = 0.0;
    for (leaf, _, host, site, anchor) in cands {
        let w = leaf / leaf_total;
        // The host's phase: the midpoint of its share of the leaf.
        let phase = before + 0.5 * w;
        before += w;
        for c in 0..k {
            let age = to_emerge * (c as f64 + phase) / k as f64;
            let count = per_round * w * (t.death_per_s.max(0.0) * (to_emerge - age)).exp();
            let body = if age <= inc { egg } else { (egg * (r * (age - inc)).exp()).min(target) };
            let organic = count * body;
            let cohort = Cohort {
                count,
                organic,
                mineral: sc.n_tissue * organic,
                energy: sc.energy_density * organic,
                age_s: age,
                unfed_s: 0.0,
                // A founding cohort's mother is a fresh draw, as a founder's scores are.
                mother: Some(crate::temperament::fresh(host_key(host) ^ DOMAIN_LARVA_MOTHER, fauna.tick ^ ((c as u64) << 48))),
                dose: 0.0,
            };
            added.organic += cohort.organic;
            added.mineral += cohort.mineral;
            added.energy += cohort.energy;
            larvae += count;
            insert_cohort(fauna, &t, lineage, host, site, anchor, cohort, || {
                host_fullness(&fv, site, host, patch_cells(&t, fv.config.voxel_m))
            });
        }
    }
    let l = fauna.ledger_mut();
    l.introduced_organic_in += added.organic;
    l.introduced_mineral_in += added.mineral;
    l.introduced_energy_in += added.energy;
    l.larva.founded += larvae;
    l.larva.founded_in.add(added);
    larvae
}

/// Test and edit access: put a cohort on a host as an introduction (booked
/// `introduced_*` and the field's `founded_in`).
/// A cohort given with no mother gets a fresh draw, as a founding one does; one given with a
/// mother keeps her.
pub(crate) fn introduce(
    fauna: &mut crate::live::Apply<'_>, lineage: Founder, host: LarvaHost, site: Site,
    anchor: Option<VineFace>, mut cohort: Cohort, flora: Option<&Flora>,
) {
    let Some(t) = fauna.config.founder(lineage).larva else { return };
    if cohort.mother.is_none() {
        let n = fauna.larvae.hosts.get(&host).map_or(0, |h| h.cohorts.len()) as u64;
        cohort.mother = Some(crate::temperament::fresh(host_key(host) ^ DOMAIN_LARVA_MOTHER, fauna.tick ^ (n << 48) ^ (1 << 47)));
    }
    let l = fauna.ledger_mut();
    l.introduced_organic_in += cohort.organic;
    l.introduced_mineral_in += cohort.mineral;
    l.introduced_energy_in += cohort.energy;
    l.larva.founded += cohort.count;
    l.larva.founded_in.add(Taken { organic: cohort.organic, mineral: cohort.mineral, energy: cohort.energy });
    insert_cohort(fauna, &t, lineage, host, site, anchor, cohort, || {
        flora.map_or(0.0, |flora| {
            let fv = flora.view();
            host_fullness(&fv, site, host, patch_cells(&t, fv.config.voxel_m))
        })
    });
}

/// **Young hatched from the soil** (RS-RIMLING, [`crate::rimling_eggs`]): `cohort` onto `host`
/// (its litter site `site`, a vine's face `anchor`), booked `hatched` and `hatched_in`: matter
/// moving inside this layer. `false`, changing nothing, for a lineage with no larva table.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hatch_onto(
    fauna: &mut crate::live::Cx<'_>,
    fv: &FloraView<'_>,
    lineage: Founder,
    host: LarvaHost,
    site: Site,
    anchor: Option<VineFace>,
    cohort: Cohort,
) -> bool {
    let Some(t) = table(fauna, lineage) else { return false };
    let l = &mut fauna.ledger_mut().larva;
    l.hatched += cohort.count;
    l.hatched_in.add(Taken { organic: cohort.organic, mineral: cohort.mineral, energy: cohort.energy });
    insert_cohort(fauna, &t, lineage, host, site, anchor, cohort, || host_fullness(fv, site, host, patch_cells(&t, fv.config.voxel_m)));
    true
}

crate::memory::owner!(HostLarvae { vectors [cohorts] maps [] fields [] });
impl cubarium_voxel::memory::HeapBytes for LarvaField {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        let n = self.hosts.len() * std::mem::size_of::<(LarvaHost, HostLarvae)>();
        r.record(&child(p, "hosts.payload_lower_bound"), n, n);
        for v in self.hosts.values() {
            v.heap_bytes(r, &child(p, "hosts.cohorts"));
        }
        r.vec(&child(p, "pool"), &self.pool);
    }
}

/// **Test plumbing** (BELLWING-LIFE): the bellwing as a larva lineage again — the retired
/// insect life's table ([`Larva::BELLWING`], what the bellwing carried at the default clocks),
/// its animal rule breeding, no nest — so the larva field's own tests have a lineage to run on.
/// The game's bellwing has no larvae.
#[cfg(test)]
pub(crate) fn insect_life(p: &mut crate::FounderPhysiology) -> Larva {
    p.larva = Some(Larva::BELLWING);
    p.nest = None;
    p.core.reproduction.breeds = true;
    Larva::BELLWING
}

/// **Test plumbing** (BELLWING-LIFE): the default config with the bellwing as a larva lineage
/// ([`insect_life`]), what the larva field's and its eaters' tests ran on before the bellwing's
/// insect life was retired.
#[cfg(test)]
pub(crate) fn insect_config() -> crate::FaunaConfig {
    let mut c = crate::FaunaConfig::default();
    insect_life(&mut c.founders[crate::Founder::Bellwing.index()]);
    // RS-RIMLING: the colonies hunted their whole territory when these tests were written; the
    // rimling's own-tree rule (`fauna.colony.hunt_home_only`) is tested on its own fixtures.
    c.colony.hunt_home_only = false;
    // RS-RIMLING: the reference world's only larva lineage is the bellwing (the rimling's young,
    // on any leafy plant, are tested on their own fixtures).
    c.founders[crate::Founder::Rimling.index()].larva = None;
    c
}

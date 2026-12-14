//! **WORLD-EDIT: animals placed, removed, lifted and set down at will** (Wrysk, 2026-10-09:
//! "ability to place/remove plants and animals in the terrarium at will. and ablity to pick
//! them up and move them"). The animal half of the edit API; `cubarium_voxel_sim::edit` is
//! the whole-world front that resolves a spot and calls these.
//!
//! Edits run between ticks only, like [`Fauna::apply`]. A refused edit leaves the layer
//! untouched: every check runs before anything changes.
//!
//! **Validity** reuses the rules the layer already runs:
//! - a walker (and a glider on the ground) needs the founding faces' clearance: water no
//!   deeper than it wades ([`FounderPhysiology::wade_depth_m`]), its whole disc clear of
//!   solid over its headroom ([`crate::disc_clear_on_face`]), and its centre no nearer the
//!   strip's `z` ends than its radius;
//! - a water-bound body (the ripple-snail) needs a face its step rule admits (standing water
//!   within its margin, or wet enough ground on land) and the same clearance;
//! - a flyer needs room on the face ([`crate::flyer_fits_on_face`]) and water under its drown
//!   depth; in the air, the introduction's own placement rule (`flight::placement`);
//! - eggs go where the lineage lays: a dormant egg is buried on any support face
//!   ([`Command::BuryClutch`]); another lineage's egg needs its [`crate::EggSite`];
//! - a rider (the lanternjaw's larva) needs a host by the hatching rule: the nearest living
//!   body not of its lineage and not itself riding, within `parasite_attach_radius_m`, with
//!   fewer than `parasite_max_per_host` riders, that bears the rider ([`crate::host_bears`]).
//!
//! **Social ties** (BONDS stage 1). No lineage keeps a group record: a pack lineage's groups
//! are read out of its bonds ([`crate::social::groups`]), labelled by their lowest paired id;
//! the herds, troops and the loftstrider calf's family are kin each body senses.
//! - `Group::Auto` on a pack lineage joins the nearest group of the lineage whose den is within
//!   half its `social.found_den_spacing_m`; with none, an adult founds a new group (its den the
//!   face it is placed on) and a juvenile joins the nearest group of the lineage anywhere
//!   (refused when there is none: a dependent needs carers).
//! - `Group::New` founds a group on the placed face (adults only); `Group::Join(label)` joins
//!   that group (same lineage only). A juvenile joins as the dependent young of the group's
//!   pair; a grown body as a newcomer tied to every grown member.
//! - On a lineage with no pack or social table, `Auto` is accepted and `New`/`Join` refused.
//! - Removing a body makes the others forget it, as a death does; a lift keeps its bonds,
//!   pedigree and den with it, and setting it down restores them.
//! - Lifting a host carries its riders; lifting a rider detaches it (booked `riders_freed`).
//!   Removing a host frees its riders where it stood, as [`Command::Remove`] does.
//!
//! **Ledger.** A placed body or egg is booked `introduced_*_in` (and counted `introduced` /
//! `eggs_buried`); a removed one `removed_*_out` with departure cause `Removed`. A lift books
//! what leaves as `removed_*_out` and a set-down books it back as `introduced_*_in`, so the
//! layer's books close while a body is held; neither is a birth or a departure. A move
//! relocates the body in place and books nothing: no matter crosses the boundary.

use cubarium_voxel::{VoxelView, World};
use cubarium_voxel_flora::{Flora, Site};
use serde::{Deserialize, Serialize};

use crate::body::WaterRule;
use crate::{
    Animal, Attachment, BirthMode, Clutch, Controller, Founder, MobilityMode, Pose, Species,
};
use crate::{FaunaCore, flight};
#[cfg(test)]
use crate::Fauna;

/// The life stage a placed animal arrives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyStage {
    /// One egg of the lineage (a clutch of one): dormant and buried for an egg-bank lineage,
    /// incubating otherwise. Refused for a lineage that bears live young.
    Egg,
    /// A juvenile at the lineage's `body_min`, a newborn's size.
    Juvenile,
    /// A grown body: the founding arrival's structure (`founding.arrival_body` of
    /// `body_max`), and at least the lineage's `birth_body`.
    Adult,
    /// **The lanternjaw's rider larva**: a juvenile attached to a host near the spot (the
    /// hatching rule's host). Only for a lineage whose eggs wait in the bank and hatch onto a
    /// host.
    Rider,
}

impl BodyStage {
    pub fn parse(s: &str) -> Option<BodyStage> {
        match s {
            "egg" => Some(BodyStage::Egg),
            "juvenile" | "young" => Some(BodyStage::Juvenile),
            "adult" => Some(BodyStage::Adult),
            "rider" | "larva" => Some(BodyStage::Rider),
            _ => None,
        }
    }
}

/// Which group a placed body belongs to (module note).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    #[default]
    Auto,
    New,
    Join(u64),
}

/// **How old a placed adult arrives** (SUMMON-AGES, Wrysk 2026-10-25: "on an easy start
/// theyre all young adults, but on a different start youd have a mix for some more
/// challenge"). Only a grown body (at least its lineage's `birth_body`) reads it: a
/// youngster or an egg already draws a newborn's whole life.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrivalAge {
    /// A steady population's age ([`crate::draw_lifespan_ticks`] arriving): some arrive old,
    /// a few die of old age early. Every placement's age unless told otherwise. A lineage
    /// with a founder age band (the Veilhound, BONDS-FOUNDERS) arrives in that band instead.
    #[default]
    Mixed,
    /// At the start of its adult life ([`crate::draw_young_lifespan_ticks`]): a newborn's
    /// whole lifespan, already `life.arriving_age_min` medians of it lived.
    Young,
}

impl ArrivalAge {
    pub fn is_mixed(&self) -> bool {
        *self == ArrivalAge::Mixed
    }
}

/// How a placed body arrives.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodySpec {
    pub stage: BodyStage,
    /// Its reserve as a fraction of what its structure carries, and its stomach as the same
    /// fraction of its capacity, `0..=1`. `None`: the founding arrival
    /// (`founding.arrival_reserve` and `founding.arrival_stomach`).
    pub fullness: Option<f64>,
    /// Its stomach alone as a fraction of its capacity, `0..=1`, over `fullness`'s (a dev
    /// placement's fixture: COLONY-QUICKS's hungry arrival). `None`: as `fullness` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stomach: Option<f64>,
    pub group: Group,
    pub heading_rad: f64,
    /// A grown body's age on arrival ([`ArrivalAge`]); a youngster or an egg ignores it.
    #[serde(default, skip_serializing_if = "ArrivalAge::is_mixed")]
    pub age: ArrivalAge,
    /// **A juvenile's structure** as a fraction of its lineage's `body_max`, kept within
    /// `[body_min, birth_body]` (a staged scene's young of a chosen size, ARRIVAL-2). `None`:
    /// `body_min`, a newborn's. Any other stage ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub juvenile_body: Option<f64>,
}

impl Default for BodySpec {
    fn default() -> BodySpec {
        BodySpec { stage: BodyStage::Adult, fullness: None, stomach: None, group: Group::Auto, heading_rad: 0.0, age: ArrivalAge::Mixed, juvenile_body: None }
    }
}

/// Where a body goes: on a support face, or (a flyer only) at an exact pose in the air.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Face(Site),
    Aloft(Pose),
}

/// What a placement made.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Placed {
    Body { id: u64, pack: Option<u64> },
    Eggs { site: Site, eggs: u32 },
}

/// **The bodies a set-down hands back** (ECS-S8b): a lifted body and its riders, with the
/// ids they had, to re-enter the layer at the edit's sync point ([`Fauna::set_down_body`],
/// [`Fauna::restore`], [`Fauna::restore_copy`]).
#[must_use]
pub(crate) struct Reentry {
    bodies: Vec<Animal>,
    /// The extensions' state of the bodies ([`Lifted`]), back on their entities once they exist.
    exts: Vec<(String, Vec<u8>)>,
}

/// **A body held off the world** ([`Fauna::lift_body`]): its whole state, its riders, its
/// controller, their side state and the extensions' state of them, and its pack's record
/// when the lift emptied the pack. It does not step. Not saved: a save while it is held
/// saves a copy back at its lift spot ([`Fauna::restore_copy`]).
///
/// **What a lift keeps** (ASTRA-FIX-2 D2): every side kind of the body and its riders — the
/// eight saved kinds (percepts, rest asks, tree checks, place memory, brain bouts, heard
/// calls, tactical memory, grooming contacts) and the session kinds that hold no place —
/// except the session kinds that hold the place it stood at, which the lift drops as a move
/// does (`forget_body`: steer, walk targets, walk pending, pressed, walk shun, route flee,
/// forage patch, rove, trapped, drop plans, wading, flushes, nest trips, hunt paths, place
/// cache). And each installed extension's state of them ([`crate::SaveExt::lift`]: a
/// colonist's components), which goes back on their entities when they re-enter. Ids kept.
pub struct Lifted {
    animal: Animal,
    riders: Vec<Animal>,
    controllers: Vec<(u64, Box<dyn Controller>)>,
    sides: Vec<(u64, crate::side::Sides)>,
    exts: Vec<(String, Vec<u8>)>,
}

impl std::fmt::Debug for Lifted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lifted")
            .field("id", &self.animal.id)
            .field("founder", &self.animal.founder)
            .field("riders", &self.riders.iter().map(|r| r.id).collect::<Vec<_>>())
            .finish()
    }
}

impl Lifted {
    pub fn id(&self) -> u64 {
        self.animal.id
    }
    /// The body as it was lifted (at its lift spot).
    pub fn animal(&self) -> &Animal {
        &self.animal
    }
    /// The riders carried with it.
    pub fn riders(&self) -> &[Animal] {
        &self.riders
    }
    /// Where it was lifted from.
    pub fn from_site(&self) -> Site {
        self.animal.site
    }
}

/// The Cubarium biological year a conception fell in that came `gestation_ticks` before a
/// birth `age_ticks` before `view`'s tick ([`cubarium_voxel::weather::Climate::year`]'s
/// clock, run back past tick 0 when it must); `None` with no year.
fn conception_year(view: &VoxelView<'_>, age_ticks: u64, gestation_ticks: u64) -> Option<i64> {
    let c = view.config;
    let day_s = c.day.day_s();
    let every = c.climate.bio_year_days;
    if !(every > 0.0) || !(day_s > 0.0) {
        return None;
    }
    let ticks = view.tick as f64 - age_ticks as f64 - gestation_ticks as f64;
    let days = ticks * cubarium_voxel::DT / day_s;
    Some((days / every).floor() as i64)
}

/// Where a body would stand: its support face, pose and mode.
#[derive(Clone, Copy, Debug)]
struct Stance {
    site: Site,
    pose: Pose,
    mode: MobilityMode,
    perch: Option<crate::Perch>,
}

impl FaunaCore {
    /// The structure a body of `founder` arrives with at `stage`.
    fn stage_body(&self, founder: Founder, spec: &BodySpec) -> f64 {
        let core = self.config.founder(founder).core;
        match spec.stage {
            BodyStage::Juvenile => spec
                .juvenile_body
                .map_or(core.body_min, |f| (f * core.body_max).min(core.birth_body).max(core.body_min)),
            BodyStage::Rider | BodyStage::Egg => core.body_min,
            BodyStage::Adult => {
                (self.config.founding.arrival_body * core.body_max).max(core.birth_body).min(core.body_max).max(core.body_min)
            }
        }
    }

    /// **Whether a body of `founder` holding `body` of structure could be at `spot`**
    /// (module note), and how it would stand there; `Err` says why not.
    pub fn check_spot(&self, world: &World, founder: Founder, body: f64, spot: Spot) -> Result<(), String> {
        self.stance(&world.view(), founder, body, spot, 0.0).map(|_| ())
    }

    fn stance(&self, view: &VoxelView<'_>, founder: Founder, body: f64, spot: Spot, heading: f64) -> Result<Stance, String> {
        // DOOR-ROUTE: placed where its own lineage could stand (a doorway's floor for the
        // colonist), by the predicate its motor and routes read.
        let open = crate::passage_view(view, founder.passes_doors());
        let view = &open;
        let phys = *self.config.founder(founder);
        let c = view.config;
        let v = c.voxel_m;
        match spot {
            Spot::Aloft(pose) => {
                let Some(fl) = phys.flight else {
                    return Err(format!("a {} cannot fly: place it on a face", founder.name()));
                };
                let (site, perch) = flight::placement(view, &phys, &fl, body, &pose)
                    .ok_or("no room in the air there (inside rock or water, no support below, or above its ceiling)")?;
                let mode = if perch.is_some() { MobilityMode::Perched } else { MobilityMode::Fly };
                Ok(Stance { site, pose, mode, perch })
            }
            Spot::Face(site) => {
                if site.x >= c.width || site.z >= c.depth || site.y + 1 >= c.height {
                    return Err("outside the world".into());
                }
                let (x, y, z) = (i64::from(site.x), site.y, site.z);
                if !view.is_support(x, y, z) {
                    return Err("not a support face (solid with open air over it)".into());
                }
                let shape = phys.body_at(body);
                let depth = view.water_depth_m(x, y, z);
                let pose = Pose { heading_rad: heading, ..Pose::at_site(site, v) };
                if phys.flight.is_some() {
                    if depth > phys.drown_depth_m(&shape) {
                        return Err(format!("under {depth:.2} m of water, deeper than a {} survives", founder.name()));
                    }
                    if !flight::flyer_fits_on_face(view, &phys, body, site, 0.0) {
                        return Err("no room for its wings on that face".into());
                    }
                    let perch = crate::Perch { kind: crate::PerchKind::Face, anchor: crate::PerchAnchor::Face(site) };
                    return Ok(Stance { site, pose, mode: MobilityMode::Perched, perch: Some(perch) });
                }
                if let Some(rule) = WaterRule::of(&phys) {
                    if !rule.admits(view, x, y, z) {
                        return Err(format!("a {} needs water there (or wet ground by it)", founder.name()));
                    }
                } else if depth > phys.wade_depth_m(&shape) {
                    return Err(format!("water {depth:.2} m deep, deeper than a {} wades", founder.name()));
                }
                let r = shape.footprint_radius();
                let zc = (f64::from(site.z) + 0.5) * v;
                if !c.topology.wraps_z() && (zc + 1e-9 < r || zc > f64::from(c.depth) * v - r + 1e-9) {
                    return Err("too near the world's edge for its body".into());
                }
                if !crate::disc_clear_on_face(view, &shape, site, phys.step_limits(v)) {
                    return Err(format!("no room for a {}'s body there (rock or a low roof)", founder.name()));
                }
                Ok(Stance { site, pose, mode: MobilityMode::Ground, perch: None })
            }
        }
    }
}

/// **The edits' body writes** (ECS-S8a): in a lane (`crate::live`); the layer's edit API
/// ([`crate::Fauna::place_body`] and the rest, below) runs each in a lane between ticks.
impl crate::live::Cx<'_> {
    fn index_of(&self, id: u64) -> Option<usize> {
        self.animals.binary_search_by_key(&id, |a| a.id).ok()
    }

    /// **The group a body of `founder` at `stage` placed on `site` would join** (BONDS stage
    /// 1: a read-out group, [`crate::social::groups`]; no record is made): `Ok(None)` for none,
    /// `Ok(Some(None))` to found a new one (a grown body alone, its den on its face),
    /// `Ok(Some(Some(label)))` to join the group labelled `label`. `Auto` joins the group
    /// whose den lies nearest within half `social.found_den_spacing_m` (a juvenile the nearest
    /// anywhere), else founds one.
    fn resolve_group(
        &self,
        view: &VoxelView<'_>,
        founder: Founder,
        stage: BodyStage,
        site: Site,
        group: Group,
    ) -> Result<Option<Option<u64>>, String> {
        let (Some(_), Some(social)) = (self.config.founder(founder).pack, self.config.founder(founder).social) else {
            return match group {
                Group::Auto => Ok(None),
                _ => Err(format!(
                    "the {} lineage keeps no group: its herds and families are kin it senses",
                    founder.name()
                )),
            };
        };
        let young = stage != BodyStage::Adult;
        let see = crate::live::AsSee::see(self);
        let groups = crate::pack::read_out_of(&see);
        let of_lineage = |g: &&crate::social::Group| g.grown.first().and_then(|&m| see.animal_by_id(m)).is_some_and(|a| a.founder == Some(founder));
        match group {
            Group::Join(label) => match groups.groups.iter().find(|g| g.label == label) {
                Some(g) if of_lineage(&g) => Ok(Some(Some(label))),
                Some(_) => Err(format!("group {label} is another lineage's")),
                // A grown body of the lineage in no group of that label (a loner, or a member
                // named by its own id): a juvenile joins it as its young, an adult beside it.
                None => match see.animal_by_id(label) {
                    Some(b) if b.founder == Some(founder) && !crate::social::dependent(&see.config, b) => Ok(Some(Some(label))),
                    _ => Err(format!("no group {label}")),
                },
            },
            Group::New if young => Err("a group is founded by an adult; a juvenile joins one as a dependent".into()),
            Group::New => Ok(Some(None)),
            Group::Auto => {
                let v = view.config.voxel_m;
                let ring = view.config.wrap_m();
                let (sx, sz) = crate::pack_centre(site, v);
                let mut best: Option<(f64, u64)> = None;
                for g in groups.groups.iter().filter(of_lineage) {
                    let Some(den) = g.grown.iter().find_map(|&m| crate::pack::den_of(&see, m)) else { continue };
                    let (px, pz) = crate::pack_centre(den, v);
                    let (dx, dz) = ring.delta((sx, sz), (px, pz));
                    let d = dx.hypot(dz);
                    if best.is_none_or(|(b, bl)| d < b || (d == b && g.label < bl)) {
                        best = Some((d, g.label));
                    }
                }
                match best {
                    Some((d, label)) if d <= 0.5 * social.found_den_spacing_m || young => Ok(Some(Some(label))),
                    _ if young => Err(format!("no {} group anywhere for a juvenile to join", founder.name())),
                    _ => Ok(Some(None)),
                }
            }
        }
    }

    /// **Body `id` placed into a group** (BONDS stage 1, [`Cx::resolve_group`]'s answer): a new
    /// group's founder gets its own den on `site` and a founder's pedigree. A body joining
    /// group `label`: a juvenile is born to the group's carrier (the body `label`: the lowest id
    /// among its paired members, else its lowest id) and that carrier's mate ([`crate::step::born_social`]: pedigree, den, care
    /// ties, odour), its recorded mother the carrier, so it is a dependent; a grown body is an
    /// unrelated newcomer carrying the carrier's odour (BONDS-ODOUR), tied at full strength both
    /// ways to every grown member and given the carrier's den. A new group's founder carries the
    /// one key of its own founding label. Returns the group's label.
    fn seat_in_group(&mut self, id: u64, site: Site, group: Option<u64>, juvenile: bool) -> Option<u64> {
        let now = self.tick;
        let i = self.index_of(id)?;
        let r = crate::bonds::Rules::of_body(&self.config, &self.animals[i])?;
        let Some(label) = group else {
            self.side.kin.insert(id, crate::kin::Kin::founder(id));
            self.side.odour.insert(id, crate::odour::arrival_odour(id));
            self.side.place_memory.entry(id).or_default().set_den(Some(site), now);
            return Some(id);
        };
        // The group of that label; else the body `label` itself (a loner, or a member named by
        // its own id), which is then the carrier.
        let (carrier, grown) = {
            let see = crate::live::AsSee::see(self);
            let ro = crate::pack::read_out_of(&see);
            match ro.groups.iter().find(|g| g.label == label) {
                Some(g) => (label, g.grown.clone()),
                None => {
                    see.animal_by_id(label)?;
                    let grown = ro.group_of(label).and_then(|l| ro.groups.iter().find(|g| g.label == l)).map_or_else(|| vec![label], |g| g.grown.clone());
                    (label, grown)
                }
            }
        };
        let den = crate::pack::den_of(self, carrier).or_else(|| grown.iter().find_map(|&m| crate::pack::den_of(self, m)));
        if juvenile {
            self.animals[i].mother = Some(carrier);
            let sire = crate::bonded::living_mate(self, carrier).map(|m| (m, self.side.kin.get(&m).copied().unwrap_or(crate::kin::Kin::founder(m))));
            crate::step::born_social(self, den, carrier, sire, &[id]);
        } else {
            self.side.kin.insert(id, crate::kin::Kin::founder(id));
            let o = self.side.odour.get(&carrier).copied().unwrap_or_else(|| crate::odour::arrival_odour(id));
            self.side.odour.insert(id, o);
            // The group's den keeps its age for the newcomer (BONDS-DENS).
            let since = grown.iter().chain(std::iter::once(&carrier)).filter_map(|m| self.side.place_memory.get(m)).filter(|m| m.den.is_some() && m.den == den).map(|m| m.den_since).min().unwrap_or(now);
            self.side.place_memory.entry(id).or_default().adopt_den(den, since, now);
            for &m in &grown {
                self.side.bonds.entry(id).or_default().note(m, crate::bonds::BondKind::Companion, 1.0, now, &r, 0);
                self.side.bonds.entry(m).or_default().note(id, crate::bonds::BondKind::Companion, 1.0, now, &r, 0);
            }
        }
        Some(label)
    }

    /// **The host a rider placed near `(x, z)` would hold** (the hatching rule, module note).
    fn host_near(&self, lineage: Founder, rider_body: f64, (x, z): (f64, f64), ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<u64> {
        let ring = ring.into();
        let radius = self.config.parasite_attach_radius_m;
        let most = self.config.parasite_max_per_host as usize;
        let mut best: Option<(f64, u64)> = None;
        for a in &self.animals {
            if a.founder == Some(lineage) || a.attached.is_some() {
                continue;
            }
            let (dx, dz) = ring.delta((x, z), (a.pose.x, a.pose.z));
            let d = dx.hypot(dz);
            if d > radius || best.is_some_and(|(b, _)| d >= b) {
                continue;
            }
            if self.animals.iter().filter(|r| r.attached == Some(Attachment { host: a.id })).count() >= most {
                continue;
            }
            if !crate::host_bears(&self.config, rider_body, a.body) {
                continue;
            }
            best = Some((d, a.id));
        }
        best.map(|(_, id)| id)
    }

    /// **Place an animal** of `founder` at `spot` as `spec` says (module note): its id and
    /// pack, or the eggs laid; `Err` with the reason, nothing changed. `flora` is read for an
    /// egg's site (litter, film, fungus). The lineage's controller is installed when a
    /// factory is registered.
    pub(crate) fn place_body(&mut self, world: &World, flora: &Flora, founder: Founder, spot: Spot, spec: BodySpec) -> Result<Placed, String> {
        let view = world.view();
        let phys = *self.config.founder(founder);
        if let Some(f) = spec.fullness
            && !(f.is_finite() && (0.0..=1.0).contains(&f))
        {
            return Err(format!("fullness {f} is not within 0..=1"));
        }
        if let Some(f) = spec.stomach
            && !(f.is_finite() && (0.0..=1.0).contains(&f))
        {
            return Err(format!("stomach {f} is not within 0..=1"));
        }
        if !spec.heading_rad.is_finite() {
            return Err("the heading is not finite".into());
        }
        if spec.stage == BodyStage::Egg {
            let Spot::Face(site) = spot else {
                return Err("an egg goes on a face".into());
            };
            return self.place_egg(world, flora, founder, site).map(|eggs| Placed::Eggs { site, eggs });
        }
        let rule = phys.core.reproduction;
        if spec.stage == BodyStage::Rider && !(rule.mode == BirthMode::Eggs && rule.dormant) {
            return Err(format!("the {} lineage has no riding stage", founder.name()));
        }
        let body = self.stage_body(founder, &spec);
        // A rider rides its host: the spot only says where to look for one.
        let stance = match (spec.stage, spot) {
            (BodyStage::Rider, Spot::Face(site)) => {
                let c = view.config;
                if site.x >= c.width || site.z >= c.depth || site.y + 1 >= c.height {
                    return Err("outside the world".into());
                }
                Stance { site, pose: Pose::at_site(site, c.voxel_m), mode: MobilityMode::Ground, perch: None }
            }
            (BodyStage::Rider, Spot::Aloft(_)) => return Err("a rider is placed near its host's face".into()),
            _ => self.stance(&view, founder, body, spot, spec.heading_rad)?,
        };
        let _v = view.config.voxel_m;
        let ring = view.config.wrap_m();
        let host = if spec.stage == BodyStage::Rider {
            Some(self.host_near(founder, body, (stance.pose.x, stance.pose.z), ring).ok_or_else(|| {
                format!(
                    "no host within {} m for a rider (a body of another lineage, not riding, with room for one, that bears it)",
                    self.config.parasite_attach_radius_m
                )
            })?)
        } else {
            None
        };
        let pack = self.resolve_group(&view, founder, spec.stage, stance.site, spec.group)?;
        let full = spec.fullness;
        let reserve = full.unwrap_or(self.config.founding.arrival_reserve).clamp(0.0, 1.0) * phys.core.reserve_of(body);
        if !self.introduce_body(world, stance.site, Species::Frondgrazer, Some(founder), body, Some(reserve), spec.heading_rad) {
            return Err("the layer refused the body".into());
        }
        let id = self.ledger.births - 1;
        self.set_arrival_stomach(id, spec.stomach.or(full).unwrap_or(self.config.founding.arrival_stomach));
        let host_pose = host.and_then(|h| self.index_of(h)).map(|i| (self.animals[i].site, self.animals[i].pose));
        // SUMMON-AGES: a young adult's life replaces the arrival's steady-population draw
        // (the same grown-body rule the arrival uses: a youngster keeps its newborn's life).
        // BONDS-FOUNDERS: a lineage with a founder age band (the Veilhound) is already a young
        // adult in that band, so the band stands.
        let young = (spec.age == ArrivalAge::Young && body >= phys.core.birth_body && phys.pack.is_none()).then(|| {
            crate::ArrivalLife {
                age_ticks: crate::young_adult_age_ticks(&self.config.life, phys.core.lifespan_median_s),
                lifespan_ticks: crate::draw_young_lifespan_ticks(&self.config.life, phys.core.lifespan_median_s, id, crate::lifespan_salt(stance.site, self.tick)),
            }
        });
        let i = self.index_of(id).expect("just placed");
        let a = &mut self.animals[i];
        if let Some(life) = young {
            a.lifespan_ticks = life.lifespan_ticks;
            a.arrival_age_ticks = life.age_ticks;
        }
        a.pose = stance.pose;
        a.mobility.mode = stance.mode;
        a.mobility.perch = stance.perch;
        if let (Some(h), Some((site, pose))) = (host, host_pose) {
            a.attached = Some(Attachment { host: h });
            a.site = site;
            a.pose = pose;
            self.ledger_mut().riders_attached += 1;
        }
        let pack_id = pack.and_then(|g| self.seat_in_group(id, stance.site, g, spec.stage != BodyStage::Adult));
        self.install_founder_controller(id, founder);
        Ok(Placed::Body { id, pack: pack_id })
    }

    /// **A calf of adult `mother`, `age_ticks` old, placed at `spot`** (CALF-PLACE, a dev
    /// scenario control): a juvenile of her lineage, placed as [`Fauna::place_body`] places
    /// one (`body_min`, a newborn's structure; its reserve and stomach at `fullness`, or the
    /// founding arrival's), facing her heading, in her pack when she has one. Then it is
    /// made the young a birth makes: its recorded mother is `mother` (the bond every reader
    /// keys on: the follow, the leash and excursions, nursing, the calls' recognised voice,
    /// the defence's own calf) and its age is `age_ticks`, its drawn lifespan kept as
    /// [`Fauna::stage_identity`] keeps it. Unlike that one, any tick: a loaded world too.
    ///
    /// Booked as a placement (`introduced_*_in`), not a birth: the mother pays nothing, and
    /// nothing is counted born or given. Her side of the birth is [`Fauna::mark_birth`],
    /// once per litter. Refused (nothing changed) for a missing, riding or not grown
    /// (`birth_body`) mother, or a lineage that lays eggs.
    pub(crate) fn place_calf(
        &mut self,
        world: &World,
        flora: &Flora,
        mother: u64,
        spot: Spot,
        age_ticks: u64,
        fullness: Option<f64>,
    ) -> Result<u64, String> {
        let m = *self.animals.get(self.index_of(mother).ok_or_else(|| format!("no animal {mother}"))?).expect("indexed");
        let founder = m.founder.ok_or("the mother has no lineage")?;
        let core = self.config.founder(founder).core;
        if core.reproduction.mode != BirthMode::Gestation {
            return Err(format!("the {} lineage lays eggs: it has no calves", founder.name()));
        }
        if m.attached.is_some() {
            return Err("the mother is riding a host".into());
        }
        if m.body < core.birth_body {
            return Err(format!("animal {mother} is not grown ({:.1} of {:.1} birth body)", m.body, core.birth_body));
        }
        let group = {
            let see = crate::live::AsSee::see(self);
            // BONDS stage 1: a pack mother's calf is her own young, in her group or beside her.
            if crate::pack::hound(&see.config, &m) { Group::Join(mother) } else { crate::pack::read_out_of(&see).group_of(mother).map_or(Group::Auto, Group::Join) }
        };
        let spec = BodySpec { stage: BodyStage::Juvenile, fullness, stomach: None, group, heading_rad: m.pose.heading_rad, age: ArrivalAge::Mixed, juvenile_body: None };
        let Placed::Body { id, .. } = self.place_body(world, flora, founder, spot, spec)? else {
            unreachable!("a juvenile is a body");
        };
        let i = self.index_of(id).expect("just placed");
        let a = &mut self.animals[i];
        if a.lifespan_ticks != 0 {
            a.lifespan_ticks = a.lifespan_ticks.saturating_sub(a.age_ticks).saturating_add(age_ticks);
        }
        a.age_ticks = age_ticks;
        a.mother = Some(mother);
        Ok(id)
    }

    /// **Her side of a birth `age_ticks` ago** (CALF-PLACE), for a mother given calves by
    /// [`Fauna::place_calf`], once per litter: what a term leaves on a mother and is still
    /// running at that age.
    /// - The refractory after a birth (`birth_interval_s`), less the age: while any is left
    ///   it holds, and her surplus window starts over as at a term.
    /// - Her breeding season (LIFE-HISTORY, `litters_per_year`): the conception
    ///   (`gestation_s` before the birth) counts against the Cubarium year it fell in, her
    ///   pack's for a pack member, so she does not conceive again in that year.
    ///
    /// Not her reserve (the calf is placed, not paid for) and not her `given`: a birth's
    /// books stay with births. A gestation she has open is left as it is. `false` when there
    /// is no such body.
    pub(crate) fn mark_birth(&mut self, view: &VoxelView<'_>, mother: u64, age_ticks: u64) -> bool {
        let Some(i) = self.index_of(mother) else { return false };
        let rule = crate::body::effective_config(&self.config, &self.animals[i]).reproduction;
        let left = rule.interval_ticks().saturating_sub(age_ticks);
        let r = &mut self.animals[i].reproduction;
        if left > r.refractory_ticks {
            r.refractory_ticks = left;
            r.surplus_ticks = 0;
            r.window.reset();
        }
        if rule.litters_per_year > 0
            && let Some(year) = conception_year(view, age_ticks, rule.gestation_ticks())
        {
            self.animals[i].reproduction.season.count(year);
        }
        true
    }

    /// One egg of `lineage` on `site` (module note): the count laid.
    fn place_egg(&mut self, world: &World, flora: &Flora, lineage: Founder, site: Site) -> Result<u32, String> {
        let view = world.view();
        let c = view.config;
        if site.x >= c.width || site.z >= c.depth || site.y + 1 >= c.height || !view.is_support(i64::from(site.x), site.y, site.z) {
            return Err("not a support face".into());
        }
        let sc = self.config.founder(lineage).core;
        let rule = sc.reproduction;
        if rule.mode != BirthMode::Eggs || !(rule.egg_organic > 0.0) {
            return Err(format!("the {} lineage bears live young", lineage.name()));
        }
        if rule.dormant {
            return if self.apply().bury_clutch(world, site, lineage, 1) { Ok(1) } else { Err("the bank refused the egg".into()) };
        }
        let ground = flora.view().ground_at(site);
        let fits = match self.config.founder(lineage).egg_site {
            crate::EggSite::Litter => ground.is_some_and(|g| g.litter > rule.litter_min),
            crate::EggSite::Film => {
                ground.is_some_and(|g| g.film > 0.0) && view.standing_depth_m(i64::from(site.x), site.y, site.z) > 0.0
            }
            crate::EggSite::Fungus => crate::step::fungus_near(&view, flora, site, rule.egg_fungus_radius_m),
            crate::EggSite::Shore => {
                self.config.founder(lineage).amphibious.is_some_and(|am| crate::shore_egg_site(&view, &am, site))
            }
            crate::EggSite::Vine => return Err(format!("a {} nests in the vines from a clinging parent", lineage.name())),
        };
        if !fits {
            return Err(format!("not where a {} lays ({:?})", lineage.name(), self.config.founder(lineage).egg_site));
        }
        let organic = rule.egg_organic;
        let (mineral, energy) = (sc.n_tissue * organic, sc.energy_density * organic);
        let laid_tick = self.tick;
        self.clutches.push(Clutch {
            site,
            count: 1,
            organic,
            mineral,
            energy,
            laid_tick,
            lineage,
            dormancy: None,
            wet_ticks: 0,
            dry_ticks: 0,
            face: None,
            temperament: None,
        });
        self.ledger_mut().eggs_buried += 1;
        self.ledger_mut().introduced_organic_in += organic;
        self.ledger_mut().introduced_mineral_in += mineral;
        self.ledger_mut().introduced_energy_in += energy;
        Ok(1)
    }

    /// **Remove body `id`**: it leaves the world with everything it holds, booked
    /// `removed_*_out`, no carcass. A host's riders are freed where it stood; its pack
    /// runs its succession.
    pub(crate) fn remove_body(&mut self, id: u64) -> Result<(), String> {
        let i = self.index_of(id).ok_or_else(|| format!("no animal {id}"))?;
        let a = self.animals.remove(i);
        self.controllers.take(id);
        self.ledger_mut().book_removed(&a);
        self.free_riders(&a, None);
        self.forget_body(id);
        self.side.place_memory.remove(&id);
        // BONDS stage 1: the others forget it, as they forget the dead.
        crate::bonded::forget_dead(self, &[a.id]);
        Ok(())
    }

    /// Every clutch of eggs on `site` out of the world, booked `removed_*_out`: the eggs taken.
    pub(crate) fn remove_clutches(&mut self, site: Site) -> u32 {
        let mut eggs = 0;
        let mut out = (0.0, 0.0, 0.0);
        self.clutches.retain(|c| {
            if c.site != site {
                return true;
            }
            eggs += c.count;
            out.0 += c.organic;
            out.1 += c.mineral;
            out.2 += c.energy;
            false
        });
        self.ledger_mut().removed_organic_out += out.0;
        self.ledger_mut().removed_mineral_out += out.1;
        self.ledger_mut().removed_energy_out += out.2;
        eggs
    }

    /// Drop body `id`'s session records (walk targets, trapped clocks, patch records…): they
    /// hold places it no longer stands at.
    fn forget_body(&mut self, id: u64) {
        self.side.steer.remove(&id);
        self.side.walk_targets.remove(&id);
        self.side.walk_pending.remove(&id);
        self.side.pressed.remove(&id);
        self.side.walk_shun.remove(&id);
        self.side.route_flee.remove(&id);
        self.side.forage.remove(&id);
        self.side.rove.remove(&id);
        self.side.trapped.remove(&id);
        self.side.drop_plans.remove(&id);
        self.side.wading.remove(&id);
        self.side.flushes.remove(&id);
        self.side.nest_trips.remove(&id);
        self.side.hunt_paths.remove(&id);
        self.side.ambush_memo.remove(&id);
        self.side.route_memo.remove(&id);
        self.side.place_cache.remove(&id);
    }

    /// **Lift body `id` off the world** (module note): it stops stepping, holding its whole
    /// state; a host carries its riders, a rider lets go of its host.
    pub(crate) fn lift_body(&mut self, id: u64) -> Result<Lifted, String> {
        let i = self.index_of(id).ok_or_else(|| format!("no animal {id}"))?;
        if crate::anchored(&self.animals[i]) {
            return Err("anchored bodies must be placed through place_colony".into());
        }
        let mut animal = self.animals.remove(i);
        if animal.attached.take().is_some() {
            self.ledger_mut().riders_freed += 1;
        }
        let mut riders = Vec::new();
        self.animals.retain(|a| {
            if a.attached == Some(Attachment { host: id }) {
                riders.push(*a);
                false
            } else {
                true
            }
        });
        let mut lifted =
            Lifted { animal, riders, controllers: Vec::new(), sides: Vec::new(), exts: Vec::new() };
        for a in std::iter::once(lifted.animal).chain(lifted.riders.iter().copied()) {
            if let Some(c) = self.controllers.take(a.id) {
                lifted.controllers.push((a.id, c));
            }
            // ASTRA-FIX-2 D2: the place-bound session kinds dropped, every other kind kept.
            self.forget_body(a.id);
            lifted.sides.push((a.id, self.side.take_all(a.id)));
            self.ledger_mut().removed_organic_out += a.stored_organic();
            self.ledger_mut().removed_mineral_out += a.stored_mineral();
            self.ledger_mut().removed_energy_out += a.stored_energy();
        }
        Ok(lifted)
    }

    /// **Set a lifted body down at `spot`**: its id. Refused (the body handed back with the
    /// reason, nothing changed) where its lineage could not be at that size.
    pub(crate) fn set_down_body(&mut self, world: &World, mut lifted: Lifted, spot: Spot) -> Result<(u64, Reentry), (Lifted, String)> {
        if crate::anchored(&lifted.animal) {
            return Err((lifted, "anchored bodies must be placed through place_colony".into()));
        }
        let Some(founder) = lifted.animal.founder else {
            return Err((lifted, "not a founder body".into()));
        };
        let view = world.view();
        let stance = match self.stance(&view, founder, lifted.animal.body, spot, lifted.animal.pose.heading_rad) {
            Ok(s) => s,
            Err(why) => return Err((lifted, why)),
        };
        place_at(&mut lifted.animal, &stance);
        let (site, pose) = (lifted.animal.site, lifted.animal.pose);
        for r in &mut lifted.riders {
            r.site = site;
            r.pose = pose;
        }
        Ok(self.restore(lifted))
    }

    /// **A lifted body back where it was lifted**, unchecked: the body, its riders and
    /// records reinserted and booked `introduced_*_in`. Its id, and the bodies to re-enter.
    pub(crate) fn restore(&mut self, lifted: Lifted) -> (u64, Reentry) {
        let Lifted { animal, riders, controllers, sides, exts } = lifted;
        let mut back = self.restore_parts(animal, &riders, &sides);
        back.exts = exts;
        for (id, c) in controllers {
            self.controllers.set(id, c);
        }
        (animal.id, back)
    }

    /// **A copy of a lifted body put back at its lift spot** (a save while it is held): the
    /// layer gets the body as it was, with no controller. Meant for a clone being saved.
    pub(crate) fn restore_copy(&mut self, lifted: &Lifted) -> Reentry {
        let mut back = self.restore_parts(lifted.animal, &lifted.riders, &lifted.sides);
        back.exts = lifted.exts.clone();
        back
    }

    fn restore_parts(
        &mut self,
        animal: Animal,
        riders: &[Animal],
        sides: &[(u64, crate::side::Sides)],
    ) -> Reentry {
        for a in std::iter::once(animal).chain(riders.iter().copied()) {
            if let (Some(r), Some(f)) = (self.census_readout_mut(), a.founder) {
                r.introduced[f.index()] += 1;
            }
            self.ledger_mut().introduced_organic_in += a.stored_organic();
            self.ledger_mut().introduced_mineral_in += a.stored_mineral();
            self.ledger_mut().introduced_energy_in += a.stored_energy();
        }
        // ASTRA-FIX-2 D2: their side state as it was lifted (it reaches their new entities from
        // the projection at the sync point that spawns them).
        for (id, s) in sides {
            self.side.put_all(*id, s.clone());
        }
        // ECS-S8b: the bodies keep the ids they had, below the newest, which a lane does not
        // take (only a new body enters one): they re-enter at the edit's sync point
        // ([`Reentry`]).
        Reentry {
            bodies: std::iter::once(animal).chain(riders.iter().copied()).collect(),
            exts: Vec::new(),
        }
    }

    /// **Move body `id` to `spot`** (a lift and a set-down in one): its riders go with it,
    /// its state and group stay. Books nothing. A rider moved lets go of its host.
    pub(crate) fn move_body(&mut self, world: &World, id: u64, spot: Spot) -> Result<(), String> {
        let i = self.index_of(id).ok_or_else(|| format!("no animal {id}"))?;
        if crate::anchored(&self.animals[i]) {
            return Err("anchored bodies must be placed through place_colony".into());
        }
        let a = self.animals[i];
        let founder = a.founder.ok_or("not a founder body")?;
        let stance = self.stance(&world.view(), founder, a.body, spot, a.pose.heading_rad)?;
        let (mut core, animals) = self.split();
        let a = &mut animals[i];
        if a.attached.take().is_some() {
            core.ledger_mut().riders_freed += 1;
        }
        place_at(a, &stance);
        let (site, pose) = (a.site, a.pose);
        for r in self.animals.iter_mut().filter(|r| r.attached == Some(Attachment { host: id })) {
            r.site = site;
            r.pose = pose;
        }
        self.forget_body(id);
        Ok(())
    }
}

/// The edit API (module note): each edit in a lane between ticks (ECS-S8a, S8b: `crate::live`).
impl crate::Fauna {
    /// **Place an animal** of `founder` at `spot` as `spec` says (module note): its id and
    /// pack, or the eggs laid; `Err` with the reason, nothing changed. `flora` is read for an
    /// egg's site (litter, film, fungus). The lineage's controller is installed when a
    /// factory is registered.
    pub fn place_body(&mut self, world: &World, flora: &Flora, founder: Founder, spot: Spot, spec: BodySpec) -> Result<Placed, String> {
        self.lane(|cx| cx.place_body(world, flora, founder, spot, spec))
    }

    /// **A calf of adult `mother`, `age_ticks` old, placed at `spot`** (CALF-PLACE, a dev
    /// scenario control): a juvenile of her lineage, placed as [`Fauna::place_body`] places
    /// one (`body_min`, a newborn's structure; its reserve and stomach at `fullness`, or the
    /// founding arrival's), facing her heading, in her pack when she has one. Then it is
    /// made the young a birth makes: its recorded mother is `mother` (the bond every reader
    /// keys on: the follow, the leash and excursions, nursing, the calls' recognised voice,
    /// the defence's own calf) and its age is `age_ticks`, its drawn lifespan kept as
    /// [`Fauna::stage_identity`] keeps it. Unlike that one, any tick: a loaded world too.
    ///
    /// Booked as a placement (`introduced_*_in`), not a birth: the mother pays nothing, and
    /// nothing is counted born or given. Her side of the birth is [`Fauna::mark_birth`],
    /// once per litter. Refused (nothing changed) for a missing, riding or not grown
    /// (`birth_body`) mother, or a lineage that lays eggs.
    pub fn place_calf(
        &mut self,
        world: &World,
        flora: &Flora,
        mother: u64,
        spot: Spot,
        age_ticks: u64,
        fullness: Option<f64>,
    ) -> Result<u64, String> {
        self.lane(|cx| cx.place_calf(world, flora, mother, spot, age_ticks, fullness))
    }

    /// **Her side of a birth `age_ticks` ago** (CALF-PLACE), for a mother given calves by
    /// [`Fauna::place_calf`], once per litter: what a term leaves on a mother and is still
    /// running at that age.
    /// - The refractory after a birth (`birth_interval_s`), less the age: while any is left
    ///   it holds, and her surplus window starts over as at a term.
    /// - Her breeding season (LIFE-HISTORY, `litters_per_year`): the conception
    ///   (`gestation_s` before the birth) counts against the Cubarium year it fell in, her
    ///   pack's for a pack member, so she does not conceive again in that year.
    ///
    /// Not her reserve (the calf is placed, not paid for) and not her `given`: a birth's
    /// books stay with births. A gestation she has open is left as it is. `false` when there
    /// is no such body.
    pub fn mark_birth(&mut self, view: &VoxelView<'_>, mother: u64, age_ticks: u64) -> bool {
        self.lane(|cx| cx.mark_birth(view, mother, age_ticks))
    }

    /// **Remove body `id`**: it leaves the world with everything it holds, booked
    /// `removed_*_out`, no carcass. A host's riders are freed where it stood; its pack
    /// runs its succession.
    pub fn remove_body(&mut self, id: u64) -> Result<(), String> {
        self.lane(|cx| cx.remove_body(id))
    }

    /// **Den `from` moved to face `to`** (BONDS stage 1, the map editor moving an occupied den):
    /// every living body whose den is `from` remembers `to` instead, as slept at now so it is
    /// not forgotten at once. Nothing else changes: the bodies stay where they stand and keep
    /// their bonds and pedigrees. Returns the bodies whose den moved, in id order (empty when
    /// no body holds `from`). The caller checks that `to` is a usable den.
    pub fn move_den(&mut self, from: Site, to: Site) -> Vec<u64> {
        self.lane(|cx| {
            let now = cx.tick;
            let mut held: Vec<u64> = cx
                .animals
                .iter()
                .map(|a| a.id)
                .filter(|id| cx.side.place_memory.get(id).and_then(|m| m.den) == Some(from))
                .collect();
            held.sort_unstable();
            if from != to {
                for &id in &held {
                    // The den moved, not a new one: it keeps its age (BONDS-DENS).
                    let m = cx.side.place_memory.entry(id).or_default();
                    let since = m.den_since;
                    m.adopt_den(Some(to), since, now);
                }
            }
            held
        })
    }

    /// Every clutch of eggs on `site` out of the world, booked `removed_*_out`: the eggs taken.
    pub fn remove_clutches(&mut self, site: Site) -> u32 {
        self.lane(|cx| cx.remove_clutches(site))
    }

    /// **Lift body `id` off the world** (module note): it stops stepping, holding its whole
    /// state; a host carries its riders, a rider lets go of its host.
    pub fn lift_body(&mut self, id: u64) -> Result<Lifted, String> {
        // Astra's Phase C follow-up F1: an extension still pending would miss the lift (module
        // note in `ext`), so a bare load refuses it.
        let pending = self.pending_exts();
        if !pending.is_empty() {
            return Err(format!("install the save extensions first (pending: {})", pending.join(", ")));
        }
        // ASTRA-FIX-2 D2: the extensions' state of the body and its riders, taken while their
        // entities stand (the lane's sync point despawns them).
        self.reconcile();
        let mut ids = vec![id];
        ids.extend(self.roster().iter().filter(|a| a.attached == Some(Attachment { host: id })).map(|a| a.id));
        ids.sort_unstable();
        let exts = self.lift_exts(&ids);
        // ECS-C-TESTS-6: the lane's sync point despawns them, but they are not leaving for good.
        self.ecs_mut().insert_resource(crate::ext::Lifting(ids));
        let lifted = self.lane(|cx| cx.lift_body(id));
        self.ecs_mut().remove_resource::<crate::ext::Lifting>();
        let mut lifted = lifted?;
        lifted.exts = exts;
        Ok(lifted)
    }

    /// **Set a lifted body down at `spot`**: its id. Refused (the body handed back with the
    /// reason, nothing changed) where its lineage could not be at that size.
    pub fn set_down_body(&mut self, world: &World, lifted: Lifted, spot: Spot) -> Result<u64, (Lifted, String)> {
        let (id, back) = self.lane(|cx| cx.set_down_body(world, lifted, spot))?;
        self.reenter(back);
        Ok(id)
    }

    /// **A lifted body back where it was lifted**, unchecked: the body, its riders and
    /// records reinserted and booked `introduced_*_in`. Its id.
    pub fn restore(&mut self, lifted: Lifted) -> u64 {
        let (id, back) = self.lane(|cx| cx.restore(lifted));
        self.reenter(back);
        id
    }

    /// **A copy of a lifted body put back at its lift spot** (a save while it is held): the
    /// layer gets the body as it was, with no controller. Meant for a clone being saved.
    pub fn restore_copy(&mut self, lifted: &Lifted) {
        let back = self.lane(|cx| cx.restore_copy(lifted));
        self.reenter(back);
    }

    /// **A set-down's bodies back in the layer** (ECS-S8b): their rows into the frozen roster
    /// at their own ids, then the sync point that gives each its entity, with the side entries
    /// the set-down wrote for it; then, for a pack member, the pack's succession over every
    /// body, as the set-down ran it after the bodies were back.
    fn reenter(&mut self, back: Reentry) {
        let Reentry { bodies, exts } = back;
        self.with_parts(|core, b| b.reenter(core, bodies));
        // ASTRA-FIX-2 D2: the extensions' state back on the new entities.
        self.reenter_exts(exts);
    }

    /// **Move body `id` to `spot`** (a lift and a set-down in one): its riders go with it,
    /// its state and group stay. Books nothing. A rider moved lets go of its host.
    pub fn move_body(&mut self, world: &World, id: u64, spot: Spot) -> Result<(), String> {
        self.lane(|cx| cx.move_body(world, id, spot))
    }
}

/// How far beside its host a freed rider looks for a face to stand on, metres from the
/// host's centre: a placement reach for the drop-off's picture, not an ecological rate.
pub(crate) const DROP_OFF_REACH_M: f64 = 1.0;

/// ECS-S8a: a lane's body write (`crate::live`).
impl crate::live::Cx<'_> {
    /// **A freed rider steps off beside its host** (Wrysk, 2026-10-09): the nearest face
    /// beside the host where the rider could stand by the edit API's own rule
    /// ([`Fauna::check_spot`]), keeping the host's heading, so the drop-off happens in view
    /// rather than inside the host's body. Rings out from half the host's length (clear of its
    /// body as drawn) to [`DROP_OFF_REACH_M`], one voxel at a time; at each distance the
    /// host's left and right first, then behind, then in front. A host off the ground (climbing, flying), or no
    /// standable face in reach, leaves the rider on the host's place, as
    /// [`crate::release`] put it. Returns whether it moved.
    pub(crate) fn step_off_beside(&mut self, view: &VoxelView<'_>, r: usize, host: &Animal) -> bool {
        let rider = self.animals[r];
        let Some((site, pose)) = self.beside_host(view, &rider, host) else {
            return false;
        };
        place_at(&mut self.animals[r], &Stance { site, pose, mode: MobilityMode::Ground, perch: None });
        true
    }
}

impl FaunaCore {
    /// **Where `rider` would step off beside `host`** ([`Fauna::step_off_beside`]'s rule, a
    /// read only): the face and pose, or `None` to stay on the host's place.
    pub fn beside_host(&self, view: &VoxelView<'_>, rider: &Animal, host: &Animal) -> Option<(Site, Pose)> {
        let rider_body = rider.body;
        let (Some(rf), Some(hf)) = (rider.founder, host.founder) else {
            return None;
        };
        if host.mobility.mode != MobilityMode::Ground || host.mobility.climb.is_some() {
            return None;
        }
        let c = view.config;
        let v = c.voxel_m;
        let rider_phys = self.config.founder(rf);
        let step = rider_phys.step_limits(v);
        // Clear of the host's whole body: half its length, so the drop-off is not hidden
        // behind a flank drawn wider than the footprint.
        let start = 0.5 * self.config.founder(hf).body_at(host.body).length_m
            + rider_phys.body_at(rider_body).footprint_radius();
        let (fx, fz) = host.pose.forward();
        // Left, right, behind, in front of the heading, as (dx, dz) unit vectors.
        let sides = [(fz, -fx), (-fz, fx), (-fx, -fz), (fx, fz)];
        let ring = c.wrap_m();
        let mut d = start.max(v);
        while d <= DROP_OFF_REACH_M.max(start) + 1e-9 {
            for (sx, sz) in sides {
                let x = (host.pose.x + sx * d).rem_euclid(ring.x_m);
                let z = host.pose.z + sz * d;
                let Some((x, z)) = c.wrap_m().canon(x, z) else { continue };
                let (cx, cz) = ((x / v).floor() as i64, (z / v).floor() as u32);
                let Ok(cx) = u32::try_from(cx.rem_euclid(i64::from(c.width))) else {
                    continue;
                };
                // The face in that column nearest the host's own layer, within a step.
                let mut faces = view.supports_in_column(i64::from(cx), cz);
                faces.sort_by_key(|&y| y.abs_diff(host.site.y));
                for y in faces {
                    let within = if y >= host.site.y { y - host.site.y <= step.up } else { host.site.y - y <= step.down };
                    if !within {
                        continue;
                    }
                    let site = Site { x: cx, y, z: cz };
                    if site == host.site {
                        continue;
                    }
                    if let Ok(s) = self.stance(view, rf, rider_body, Spot::Face(site), host.pose.heading_rad)
                        && s.mode == MobilityMode::Ground
                    {
                        return Some((s.site, s.pose));
                    }
                }
            }
            d += v;
        }
        None
    }
}

/// A body put on a stance: its face, pose and mode, off any wall, not falling.
fn place_at(a: &mut Animal, s: &Stance) {
    a.site = s.site;
    a.pose = s.pose;
    a.mobility = crate::Mobility { mode: s.mode, perch: s.perch, ..crate::Mobility::default() };
    a.speed_m_s = 0.0;
}

#[cfg(test)]
#[path = "calve_tests.rs"]
mod calve_tests;

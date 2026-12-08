//! **A save whose animals this build cannot read, re-founded** (`design/save-refound-plan-2026-12-08.md`).
//!
//! A saved world is land, water, plants, colony and animals. When the animal layer's schema is
//! not this build's, the land, water and plants load as saved and the animals are put in fresh
//! through the calls a new world uses to found and arrive them: no old animal state is read and
//! there is no second way to make an animal.
//!
//! - **What was there** comes from the save's [`AnimalSummary`] (`animals.json`, written beside
//!   every save by this build): each lineage's living bodies, eggs, rimling heads, arrival state
//!   and places, and each colonist's id and place. A save made before the summary has only its
//!   `meta.json` counts ([`AnimalSummary::from_counts`]); a save with neither re-founds nothing
//!   now and opens the roster a new world opens.
//! - **The animals** ([`refound`]): in [`Founder::ALL`] order, the tree-guard colonies by the
//!   founding's per-host call, every other lineage with anything saved by
//!   [`crate::habitat::arrive_near`] (a body-founded lineage near its saved places, within
//!   [`NEAR_M`]), then the arrival's own follow-up. The roster opens as a new world's
//!   ([`crate::arrival::open`], groups from the founding's own computation) with every lineage
//!   placed now, or saved as arrived with nothing left, opened as arrived.
//! - **The colony** is read apart from the envelope (the fauna file's trailer) and its
//!   colonists put back on new bodies under new ids ([`Refounded::colonists`]). A colony that
//!   cannot be read is lost, and a save that had colonists gets a landing party
//!   ([`crate::land_layers`]).

use serde::{Deserialize, Serialize};

use cubarium_voxel::World;
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{Fauna, Founder, Founding};
use cubarium_voxel_flora::Flora;

use crate::habitat;

/// **How near a re-founded body lands to a saved place**, metres: a body-founded lineage's site
/// rule runs first on the support faces within this of any of its saved places. A load
/// tolerance, not an ecological number.
pub const NEAR_M: f64 = 4.0;

/// The summary's own format number: informative, never refused.
pub const SUMMARY_FORMAT: u32 = 1;

/// **What a save's animal layer held**, in plain JSON beside the save, read only by a
/// re-founding load. Every field defaults, unknown fields are ignored, and the arrival state is
/// a word read with a fallback, so a summary from another build still reads.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimalSummary {
    /// [`SUMMARY_FORMAT`] when written.
    pub format: u32,
    /// The animal layer's tick when written.
    pub tick: u64,
    /// The animal schema written beside it.
    pub fauna_schema: u32,
    /// One per lineage with anything (bodies, eggs, heads) or on the roster.
    pub lineages: Vec<LineageLine>,
    pub colonists: Vec<ColonistLine>,
}

/// One lineage of an [`AnimalSummary`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LineageLine {
    /// Its code name ([`Founder::name`]).
    pub name: String,
    /// `"off"`, `"pending"` or `"arrived"` (anything else reads as not arrived).
    pub arrival: String,
    /// Living bodies.
    pub bodies: u32,
    /// A clutch lineage's buried eggs.
    pub eggs: u32,
    /// The rimling's counted heads (eggs, young and adults), the unit its arrival takes.
    pub heads: u64,
    /// Each body's place, `[x, y, z]` metres rounded to 0.5 m.
    pub at: Vec<[f32; 3]>,
}

/// One colonist of an [`AnimalSummary`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColonistLine {
    pub id: u64,
    pub at: [f32; 3],
    pub age_ticks: u64,
}

fn half_metre(v: f64) -> f32 {
    ((v * 2.0).round() / 2.0) as f32
}

fn arrival_word(state: ArrivalState) -> &'static str {
    match state {
        ArrivalState::Off => "off",
        ArrivalState::Pending => "pending",
        ArrivalState::Arrived => "arrived",
    }
}

fn founder_named(name: &str) -> Option<Founder> {
    Founder::ALL.into_iter().find(|f| f.name() == name)
}

impl LineageLine {
    /// Whether the save held any of it.
    fn anything(&self) -> bool {
        self.bodies > 0 || self.eggs > 0 || self.heads > 0
    }
}

impl AnimalSummary {
    /// The summary of `fauna` now. The colonist lineage is in [`AnimalSummary::colonists`],
    /// not in [`AnimalSummary::lineages`].
    pub fn of(fauna: &Fauna) -> AnimalSummary {
        let v = fauna.view();
        let arrivals = fauna.arrivals();
        let mut lines: Vec<LineageLine> = Founder::ALL
            .into_iter()
            .map(|f| LineageLine {
                name: f.name().to_string(),
                arrival: arrival_word(arrivals.lineages[f.index()].state).to_string(),
                ..LineageLine::default()
            })
            .collect();
        for a in v.animals.iter() {
            let Some(f) = a.founder else { continue };
            let line = &mut lines[f.index()];
            line.bodies += 1;
            line.at.push([half_metre(a.pose.x), half_metre(a.pose.y_m), half_metre(a.pose.z)]);
        }
        for c in v.clutches.iter() {
            lines[c.lineage.index()].eggs += c.count;
        }
        let stock = v.rimling_stocks();
        lines[Founder::Rimling.index()].heads = stock.eggs + stock.young.max(0.0).round() as u64 + stock.adults;
        let colonists = cubarium_voxel_colony::colonists(fauna)
            .into_iter()
            .filter_map(|(id, _)| v.animal(id))
            .map(|a| ColonistLine {
                id: a.id,
                at: [half_metre(a.pose.x), half_metre(a.pose.y_m), half_metre(a.pose.z)],
                age_ticks: a.age_ticks,
            })
            .collect();
        let lineages = lines
            .into_iter()
            .enumerate()
            .filter(|(i, l)| Founder::ALL[*i] != Founder::Colonist && (l.anything() || l.arrival != "off"))
            .map(|(_, l)| l)
            .collect();
        AnimalSummary { format: SUMMARY_FORMAT, tick: fauna.tick(), fauna_schema: cubarium_voxel_fauna::SCHEMA, lineages, colonists }
    }

    /// A summary from `meta.json`'s living bodies per lineage (a save made before the summary):
    /// counts only, no places, no arrival state; the colonist lineage's count is left out
    /// ([`Refounding::read`] reads it as the colonists the save had).
    pub fn from_counts(animals: &[(String, u32)]) -> AnimalSummary {
        AnimalSummary {
            lineages: animals
                .iter()
                .filter(|(name, n)| *n > 0 && name != Founder::Colonist.name())
                .map(|(name, n)| LineageLine { name: name.clone(), bodies: *n, ..LineageLine::default() })
                .collect(),
            ..AnimalSummary::default()
        }
    }

    /// The summary as JSON bytes.
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("an animal summary serialises")
    }

    /// A summary from JSON bytes: missing fields default and unknown fields are ignored.
    pub fn from_json(bytes: &[u8]) -> Result<AnimalSummary, String> {
        serde_json::from_slice(bytes).map_err(|e| format!("the animal summary does not read: {e}"))
    }
}

/// Where a re-founding's counts came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The save's [`AnimalSummary`].
    Summary,
    /// `meta.json`'s counts (a save made before the summary).
    MetaCounts,
    /// Neither: nothing placed now; the roster a new world opens.
    Nothing,
}

/// The colony a re-founding puts back.
pub enum ColonyPart {
    /// The save had no colony state and no colonists.
    None,
    /// Read apart and every old animal id released: put back with its colonists on new bodies.
    Kept(colony_reader::Detached),
    /// It could not be read (why): lost, and a save that had colonists gets a landing party.
    Lost(String),
}

/// **What a re-founding load knows** before it places anything ([`Refounding::read`]).
pub struct Refounding {
    pub summary: AnimalSummary,
    pub source: Source,
    pub colony: ColonyPart,
    /// The saved animal layer's schema (a named envelope's or a positional file's tag); none
    /// when its head does not read.
    pub found_schema: Option<u32>,
    /// How many colonists the save had: the summary's, else `meta.json`'s colonist count, and
    /// no fewer than the colony read apart holds.
    pub saved_colonists: u32,
    /// The tick the re-founded animal layer stands at ([`refound`]): the saved layer's own
    /// (the summary's `tick`), else the one [`Refounding::read`] was given. The colony's
    /// ticks are the save's, so its layer must stand at the saved tick before it is attached.
    pub tick: u64,
}

impl Refounding {
    /// From the decompressed fauna bytes (their head, the colony read apart from the trailer
    /// and detached) and what else the save has: its summary, else `meta.json`'s counts. `tick`
    /// is the saved world's tick, used as the animal layer's when the summary does not give
    /// that ([`Refounding::tick`]); the detached colony is booked at it.
    pub fn read(fauna_bytes: &[u8], summary: Option<AnimalSummary>, meta_counts: Option<&[(String, u32)]>, tick: u64) -> Refounding {
        use cubarium_voxel::statecodec::{Head, head};
        let found_schema = head(fauna_bytes).map(|h| match h {
            Head::Named(t) | Head::Positional(t) => t,
        });
        let meta_colonists = meta_counts
            .and_then(|m| m.iter().find(|(name, _)| name == Founder::Colonist.name()).map(|(_, n)| *n))
            .unwrap_or(0);
        let (summary, source, listed) = match (summary, meta_counts) {
            (Some(s), _) => {
                let n = s.colonists.len() as u32;
                (s, Source::Summary, n)
            }
            (None, Some(m)) => (AnimalSummary::from_counts(m), Source::MetaCounts, meta_colonists),
            (None, None) => (AnimalSummary::default(), Source::Nothing, 0),
        };
        let tick = if source == Source::Summary && summary.tick > 0 { summary.tick } else { tick };
        let colony = read_colony(fauna_bytes, tick);
        let kept = match &colony {
            ColonyPart::Kept(d) => d.colonists.len() as u32,
            _ => 0,
        };
        let saved_colonists = listed.max(kept);
        let colony = match colony {
            ColonyPart::None if saved_colonists > 0 => ColonyPart::Lost("the save carries no colony state".to_string()),
            other => other,
        };
        Refounding { summary, source, colony, found_schema, saved_colonists, tick }
    }
}

/// The colony entry of the fauna file's trailer, read apart from the envelope and detached;
/// [`ColonyPart::None`] when the trailer has no colony entry.
fn read_colony(fauna_bytes: &[u8], tick: u64) -> ColonyPart {
    let exts = match cubarium_voxel_fauna::exts_apart(fauna_bytes) {
        Ok(exts) => exts,
        Err(e) => return ColonyPart::Lost(format!("the animal file's extensions do not read: {e:#}")),
    };
    let Some((_, bytes)) = exts.iter().find(|(name, _)| name == cubarium_voxel_colony::SAVE_NAME) else {
        return ColonyPart::None;
    };
    match colony_reader::detach(bytes, tick) {
        Ok(d) => ColonyPart::Kept(d),
        Err(e) => ColonyPart::Lost(format!("{e:#}")),
    }
}

/// The colony reader (READ-APART): `detach` reads a colony save apart from its animals,
/// `attach` binds its records onto new bodies.
use cubarium_voxel_colony::codec as colony_reader;

/// **What a re-founding did**: the source note's facts, for the load note.
#[derive(Clone, Debug, PartialEq)]
pub struct Refounded {
    pub source: Source,
    pub found_schema: Option<u32>,
    /// Each lineage with anything saved, in [`Founder::ALL`] order: `(lineage, asked, placed,
    /// elsewhere)`. `asked` is the saved count in what `placed` counts: bodies, plus eggs for a
    /// clutch lineage and heads for the rimling (whose placement counts eggs and young);
    /// `elsewhere` the bodies placed beyond [`NEAR_M`] of every saved place.
    pub lineages: Vec<(Founder, usize, usize, usize)>,
    /// Saved lineage names this build does not have, left out.
    pub skipped: Vec<String>,
    /// Each colonist the colony kept, `(old id, new id)`; `None` when no body could be placed
    /// for it (its carry set down at its saved place).
    pub colonists: Vec<(u64, Option<u64>)>,
    /// Colonists a landing party brought (the colony lost).
    pub landed: u32,
    /// Why the colony was lost, when it was.
    pub colony_lost: Option<String>,
}

/// **The founding unit count** for `saved` of lineage `f`: bodies; packs of its arrival size,
/// rounded up; clutches of its founding clutch from bodies and eggs, rounded up; rimling heads;
/// the skewgaze as one pair. At least one unit when anything was saved.
fn units_of(fauna: &Fauna, f: Founder, line: &LineageLine) -> usize {
    let phys = fauna.config().founder(f);
    let bodies = line.bodies as usize;
    let units = match phys.founding {
        Founding::Pack => bodies.div_ceil(phys.pack.map_or(1, |k| k.arrival_bodies()).max(1)),
        Founding::Clutches => (bodies + line.eggs as usize).div_ceil(phys.core.reproduction.clutch_size.max(1) as usize),
        Founding::Pods => line.heads as usize,
        Founding::Bodies if f == Founder::Skewgaze => 2,
        _ => bodies,
    };
    if line.anything() { units.max(1) } else { 0 }
}

/// The saved count in what an arrival's return counts ([`Refounded::lineages`]' `asked`).
fn asked_of(fauna: &Fauna, f: Founder, line: &LineageLine) -> usize {
    match fauna.config().founder(f).founding {
        Founding::Clutches => line.bodies as usize + line.eggs as usize,
        Founding::Pods => line.heads as usize,
        _ => line.bodies as usize,
    }
}

/// **Re-found the animals** on `fauna`, a fresh layer of this build's animal config, over the
/// loaded `world` and `flora`, as `plan` says (module note). The colony layer is installed on
/// it. Every body placed comes from the founding's and the arrival's own calls; the caller
/// gives the layer its drivers as for any load ([`crate::saved::restore`]). Between ticks.
pub fn refound(world: &World, flora: &mut Flora, fauna: &mut Fauna, plan: Refounding) -> Refounded {
    // The layer stands at the saved animal clock before anything is placed on it.
    if let Err(e) = fauna.core_mut().stand_at(plan.tick) {
        eprintln!("cubarium re-founding: the animal layer stays at tick {}: {e}", fauna.tick());
    }
    if let Err(e) = crate::saved::install_layers(fauna) {
        eprintln!("cubarium re-founding: the colony layer would not install: {e:#}");
    }
    // The colony's world geometry, which `Sim::new` gives a layer: its colonist placement and
    // a landing's store read it before there is a Sim.
    if fauna.ecs().get_resource::<cubarium_voxel_colony::Geometry>().is_none() {
        fauna.ecs_mut().insert_resource(cubarium_voxel_colony::Geometry::new(world.config()));
    }
    // Every lineage's heuristic as its birth factory, as a founding has them before it places
    // a body (a body introduced with no factory stands without a controller).
    habitat::install_heuristics(fauna);
    let mut out = Refounded {
        source: plan.source,
        found_schema: plan.found_schema,
        lineages: Vec::new(),
        skipped: Vec::new(),
        colonists: Vec::new(),
        landed: 0,
        colony_lost: None,
    };
    // Each saved line by this build's lineage; a name it does not have is skipped and named.
    let mut lines: [Option<&LineageLine>; Founder::COUNT] = [None; Founder::COUNT];
    for line in &plan.summary.lineages {
        match founder_named(&line.name) {
            Some(Founder::Colonist) => {}
            Some(f) => {
                lines[f.index()].get_or_insert(line);
            }
            None => {
                if line.anything() && !out.skipped.contains(&line.name) {
                    out.skipped.push(line.name.clone());
                }
            }
        }
    }

    // The animals, in the founding's order (prey before hunters).
    let mut placed_units = [0usize; Founder::COUNT];
    let mut placed_bodies = [0usize; Founder::COUNT];
    for f in Founder::ALL {
        if f == Founder::Colonist {
            continue;
        }
        let Some(line) = lines[f.index()] else { continue };
        if !line.anything() {
            continue;
        }
        let asked = asked_of(fauna, f, line);
        if fauna.config().founder(f).founding == Founding::PerHost {
            let placed = if fauna.config().colony.found_per_host { fauna.found_colonies(world, flora) } else { 0 };
            placed_bodies[f.index()] = placed;
            out.lineages.push((f, asked, placed, 0));
            continue;
        }
        let units = units_of(fauna, f, line);
        let near: Vec<[f64; 3]> = line.at.iter().map(|p| p.map(f64::from)).collect();
        let births_before = fauna.view().ledger.births;
        let (placed, elsewhere) = habitat::arrive_near(world, flora, fauna, f, units, &near);
        crate::arrival::pair_nesters(fauna, f, births_before);
        if placed > 0 {
            placed_units[f.index()] = if f == Founder::Rimling { placed } else { units };
            placed_bodies[f.index()] = placed;
        }
        out.lineages.push((f, asked, placed, elsewhere));
    }

    // The roster a new world opens, with every lineage placed now (or saved as arrived with
    // nothing left: an extinct Veilhound stays extinct) opened as arrived.
    if fauna.config().founding.arrival.by_capacity() {
        let config = fauna.config().clone();
        let sites = habitat::support_sites(world);
        let scale = habitat::land_scale(&config.founding, habitat::land_m2(world, &sites));
        let wanted = habitat::scaled_founder_counts(&config, config.founder_counts(), scale);
        let mut groups = habitat::roster_groups(&config, &wanted, &[0; Founder::COUNT]);
        for f in Founder::ALL {
            let i = f.index();
            if groups[i].0 == ArrivalState::Off {
                continue;
            }
            let gone = lines[i].is_some_and(|l| l.arrival == "arrived" && !l.anything());
            if placed_bodies[i] > 0 || gone {
                groups[i].0 = ArrivalState::Arrived;
            }
        }
        crate::arrival::open(world, flora, fauna, groups, wanted);
        for f in Founder::ALL {
            let i = f.index();
            if groups[i].0 == ArrivalState::Arrived && placed_bodies[i] > 0 {
                let r = &mut fauna.arrivals_mut().lineages[i];
                r.arrived_bodies = placed_bodies[i];
                r.arrived_units = placed_units[i];
            }
        }
    }

    // The colony.
    match plan.colony {
        ColonyPart::None => {}
        ColonyPart::Kept(detached) => {
            out.colonists = place_colonists(world, flora, fauna, &detached);
            let attached = colony_reader::attach(fauna, detached, &out.colonists);
            if let Ok(a) = &attached
                && a.set_down > 0
            {
                eprintln!("cubarium re-founding: {} of {} colonists bound; {} carried stocks set down", a.bound, out.colonists.len(), a.set_down);
            }
            if let Err(e) = attached {
                // Refused before it wrote anything: the bodies placed for the records stand as
                // colonists of a fresh colony, else a landing party comes down.
                out.colony_lost = Some(format!("{e:#}"));
                let placed: Vec<u64> = out.colonists.iter().filter_map(|c| c.1).collect();
                out.colonists.clear();
                for id in &placed {
                    if let Err(e) = cubarium_voxel_colony::make_colonist(fauna, *id) {
                        eprintln!("cubarium re-founding: body {id} could not join the colony: {e}");
                    }
                }
                if placed.is_empty() {
                    land_party(world, flora, fauna, &plan.summary, plan.saved_colonists, &mut out);
                } else {
                    out.landed = placed.len() as u32;
                }
            }
        }
        ColonyPart::Lost(why) => {
            out.colony_lost = Some(why);
            land_party(world, flora, fauna, &plan.summary, plan.saved_colonists, &mut out);
        }
    }
    out
}

/// A new body for each colonist record of `detached`, at its saved place, with a landing's
/// spec (young, its reserve and stomach full): the face nearest the place within [`NEAR_M`]
/// that takes it, by the layer's own body placement ([`Fauna::place_body`], the call
/// [`crate::edit::Edit::place_animal`] makes). It is not made a colonist here: the colony's
/// [`colony_reader::attach`] binds each record onto its body. `(old id, new id)` in record
/// order; `None` where no face near the place took a body.
fn place_colonists(
    world: &World,
    flora: &mut Flora,
    fauna: &mut Fauna,
    detached: &colony_reader::Detached,
) -> Vec<(u64, Option<u64>)> {
    detached.colonists.iter().map(|r| (r.id, place_colonist_body(world, flora, fauna, r.at))).collect()
}

/// One colonist-lineage body on the face nearest `at` (metres) within [`NEAR_M`] that takes it.
fn place_colonist_body(world: &World, flora: &Flora, fauna: &mut Fauna, at: [f64; 3]) -> Option<u64> {
    let spec = cubarium_voxel_fauna::BodySpec {
        age: cubarium_voxel_fauna::ArrivalAge::Young,
        fullness: Some(1.0),
        stomach: Some(1.0),
        ..cubarium_voxel_fauna::BodySpec::default()
    };
    let c = world.config();
    let (v, wm) = (c.voxel_m, c.wrap_m());
    let short = |d: f64, period: f64| if period > 0.0 { let d = d.rem_euclid(period); d.min(period - d) } else { d.abs() };
    let mut faces: Vec<(f64, crate::Site)> = habitat::near_faces(world, &[at], NEAR_M)
        .into_iter()
        .map(|s| {
            let dx = short((f64::from(s.x) + 0.5) * v - at[0], wm.x_m);
            let dz = short((f64::from(s.z) + 0.5) * v - at[2], wm.z_m);
            let dy = f64::from(s.y + 1) * v - at[1];
            ((dx * dx + dy * dy + dz * dz).sqrt(), s)
        })
        .collect();
    faces.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    faces.into_iter().find_map(|(_, s)| {
        match fauna.place_body(world, flora, Founder::Colonist, cubarium_voxel_fauna::Spot::Face(s), spec) {
            Ok(cubarium_voxel_fauna::Placed::Body { id, .. }) => Some(id),
            _ => None,
        }
    })
}

/// The landing party for a lost colony, when the save had colonists: the party knob's young
/// adults with their store and provisions, at the first saved colonist's place, else the
/// readiness check's site.
fn land_party(world: &World, flora: &mut Flora, fauna: &mut Fauna, summary: &AnimalSummary, saved: u32, out: &mut Refounded) {
    if saved == 0 {
        return;
    }
    let party = fauna.config().settlement.landing.party;
    let mut tried = Vec::new();
    if let Some(c) = summary.colonists.first() {
        tried.push(c.at.map(f64::from));
    }
    let mut why = "no landing site for the colonists".to_string();
    for k in 0..2 {
        if k == 1 {
            match cubarium_voxel_colony::readiness::report(world, flora, fauna, party).site {
                Some(site) => tried.push(site),
                None => break,
            }
        }
        let Some(&at) = tried.get(k) else { continue };
        match crate::land_layers(world, flora, fauna, at, None, cubarium_voxel_fauna::ArrivalAge::Young) {
            Ok((_, n)) => {
                out.landed = n;
                return;
            }
            Err(e) => why = e,
        }
    }
    eprintln!("cubarium re-founding: the landing party could not land: {why}");
}

#[cfg(test)]
#[path = "refound_tests.rs"]
mod tests;

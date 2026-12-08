//! **Population intent** (map editor plan §4, contract
//! `design/handoffs/map-editor-2-contract-2026-10-24.md` §2 and §4): the life a map asks for,
//! as entries with **editor IDs** that never change and are never reused.
//!
//! - [`freeze`] writes a founded world's life as entries: every stand, ground-cover patch,
//!   body, egg and pack den, and as `extras` everything no edit op can place (logs, litter,
//!   glassfilm, seed banks, latticevines, larvae).
//! - [`apply`] places the entries on a world through the real placement checks
//!   ([`crate::edit::Edit`]). A refused entry is reported and **stays** in the intent.
//! - [`digest`] is the map's `P#`; [`parse`] reads a map's `population_intent`.
//!
//! A re-apply is approximate: the edit API offers three plant stages and three body stages,
//! so a grown size is placed at the nearest one (a plant with its wood fraction is painted
//! exactly when the site takes a grown plant), and the extras are not placed at all.

use std::collections::BTreeMap;

use cubarium_voxel::World;
use cubarium_voxel_fauna::{BodySpec, BodyStage, Fauna, Founder, Group, MobilityMode, Placed as FaunaPlaced};
use cubarium_voxel_flora::{Flora, PlantPlaced, PlantStage, Site, Species};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use sha2::{Digest, Sha256};

use super::LayerConfig;
use super::checks::Cancelled;
use crate::edit::{At, Cover, Edit};
use crate::habitat::{FoundingPhase, FoundingWatch};

/// The schema version [`parse`] reads and [`freeze`] writes.
pub const VERSION: u32 = 1;

/// The digest's domain prefix (contract §4).
const DIGEST_DOMAIN: &[u8] = cubarium_voxel::map::digest::POPULATION_DOMAIN;

/// How a map gets its life (plan §4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// No life.
    #[default]
    None,
    /// The founding table places it, as New world does.
    Automatic,
    /// The entries place it.
    Authored,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::None => "none",
            Mode::Automatic => "automatic",
            Mode::Authored => "authored",
        }
    }

    pub fn parse(s: &str) -> Option<Mode> {
        [Mode::None, Mode::Automatic, Mode::Authored].into_iter().find(|m| m.name() == s)
    }
}

/// Where a frozen population came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub placement_seed: u64,
    pub terrain_digest: Option<String>,
    pub water_digest: Option<String>,
    pub tick: u64,
}

/// A pack's den: its `id` is the pack's editor ID, which members name as `pack`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DenEntry {
    pub id: u64,
    pub lineage: String,
    pub face: [u32; 3],
}

/// The stage a body entry is placed at ([`BodyStage`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimalStage {
    Adult,
    Juvenile,
    Egg,
    Rider,
}

impl AnimalStage {
    fn body_stage(self) -> BodyStage {
        match self {
            AnimalStage::Adult => BodyStage::Adult,
            AnimalStage::Juvenile => BodyStage::Juvenile,
            AnimalStage::Egg => BodyStage::Egg,
            AnimalStage::Rider => BodyStage::Rider,
        }
    }
}

/// Where a body entry stands: a support face, or (a flyer) a point in the air, metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimalAt {
    Face([u32; 3]),
    Aloft([f64; 3]),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimalEntry {
    pub id: u64,
    pub lineage: String,
    pub stage: AnimalStage,
    pub at: AnimalAt,
    pub heading_rad: f64,
    pub fullness: Option<f64>,
    /// The editor ID of the den whose pack it belongs to.
    pub pack: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlantEntry {
    pub id: u64,
    pub species: String,
    pub face: [u32; 3],
    pub stage: PlantStage,
    /// Its wood as a share of the species' `wood_max`, when known.
    pub wood_frac: Option<f64>,
}

/// A painted ground-cover patch: `amount` of the species' `wood_max` on each face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoverEntry {
    pub id: u64,
    pub species: String,
    pub faces: Vec<[u32; 3]>,
    pub amount: f64,
}

/// Something the founding seeded that no edit op places, kept so it is counted and seen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Extra {
    pub id: u64,
    pub kind: String,
    pub face: [u32; 3],
    #[serde(flatten)]
    pub more: BTreeMap<String, serde_json::Value>,
}

/// One authored entry, addressed by its stable editor ID.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Entry { Plant(PlantEntry), Animal(AnimalEntry), Den(DenEntry), Cover(CoverEntry), Extra(Extra) }
impl Entry {
    pub fn id(&self) -> u64 {
        match self { Self::Plant(e) => e.id, Self::Animal(e) => e.id, Self::Den(e) => e.id,
            Self::Cover(e) => e.id, Self::Extra(e) => e.id }
    }
    pub fn kind(&self) -> &'static str {
        match self { Self::Plant(_) => "plant", Self::Animal(_) => "animal", Self::Den(_) => "den",
            Self::Cover(_) => "cover", Self::Extra(_) => "extra" }
    }
    pub fn code(&self) -> &str {
        match self { Self::Plant(e) => &e.species, Self::Animal(e) => &e.lineage,
            Self::Den(e) => &e.lineage, Self::Cover(e) => &e.species,
            Self::Extra(e) => e.more.get("species").or_else(|| e.more.get("lineage"))
                .and_then(serde_json::Value::as_str).unwrap_or(&e.kind) }
    }
    pub fn face(&self) -> Option<[u32; 3]> {
        match self { Self::Plant(e) => Some(e.face), Self::Den(e) => Some(e.face),
            Self::Extra(e) => Some(e.face), Self::Cover(e) => e.faces.first().copied(),
            Self::Animal(e) => match e.at { AnimalAt::Face(f) => Some(f), AnimalAt::Aloft(_) => None } }
    }
}

/// **A map's population intent** (contract §4's schema).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PopulationIntent {
    pub version: u32,
    pub mode: Mode,
    /// The next editor ID to hand out; every entry's is below it.
    pub next_id: u64,
    #[serde(default)]
    pub counts: Option<BTreeMap<String, usize>>,
    #[serde(default)]
    pub source: Option<Source>,
    #[serde(default)]
    pub dens: Vec<DenEntry>,
    #[serde(default)]
    pub animals: Vec<AnimalEntry>,
    #[serde(default)]
    pub plants: Vec<PlantEntry>,
    #[serde(default)]
    pub cover: Vec<CoverEntry>,
    #[serde(default)]
    pub extras: Vec<Extra>,
}

impl Default for PopulationIntent {
    fn default() -> Self {
        Self {
            version: VERSION,
            mode: Mode::None,
            next_id: 1,
            counts: None,
            source: None,
            dens: Vec::new(),
            animals: Vec::new(),
            plants: Vec::new(),
            cover: Vec::new(),
            extras: Vec::new(),
        }
    }
}

/// Entries of each kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct EntryCounts {
    pub plants: usize,
    pub animals: usize,
    pub dens: usize,
    pub cover: usize,
    pub extras: usize,
}

impl PopulationIntent {
    /// Look up an entry without changing the intent.
    pub fn all(&self) -> Vec<Entry> {
        self.plants.iter().cloned().map(Entry::Plant)
            .chain(self.cover.iter().cloned().map(Entry::Cover))
            .chain(self.dens.iter().cloned().map(Entry::Den))
            .chain(self.animals.iter().cloned().map(Entry::Animal))
            .chain(self.extras.iter().cloned().map(Entry::Extra)).collect()
    }
    pub fn get(&self, id: u64) -> Option<Entry> {
        if let Some(e) = self.plants.iter().find(|e| e.id == id) { return Some(Entry::Plant(e.clone())); }
        if let Some(e) = self.animals.iter().find(|e| e.id == id) { return Some(Entry::Animal(e.clone())); }
        if let Some(e) = self.dens.iter().find(|e| e.id == id) { return Some(Entry::Den(e.clone())); }
        if let Some(e) = self.cover.iter().find(|e| e.id == id) { return Some(Entry::Cover(e.clone())); }
        if let Some(e) = self.extras.iter().find(|e| e.id == id) { return Some(Entry::Extra(e.clone())); }
        None
    }
    /// Remove only this entry; pack membership is handled by the session.
    pub fn take(&mut self, id: u64) -> Option<Entry> {
        if let Some(i) = self.plants.iter().position(|e| e.id == id) { return Some(Entry::Plant(self.plants.remove(i))); }
        if let Some(i) = self.animals.iter().position(|e| e.id == id) { return Some(Entry::Animal(self.animals.remove(i))); }
        if let Some(i) = self.dens.iter().position(|e| e.id == id) { return Some(Entry::Den(self.dens.remove(i))); }
        if let Some(i) = self.cover.iter().position(|e| e.id == id) { return Some(Entry::Cover(self.cover.remove(i))); }
        if let Some(i) = self.extras.iter().position(|e| e.id == id) { return Some(Entry::Extra(self.extras.remove(i))); }
        None
    }
    /// Replace by ID, or restore an entry whose ID has already been issued.
    pub fn put(&mut self, e: Entry) {
        assert!(e.id() < self.next_id, "entry ID must already be issued");
        self.take(e.id());
        match e {
            Entry::Plant(e) => self.plants.push(e),
            Entry::Animal(e) => self.animals.push(e),
            Entry::Den(e) => self.dens.push(e),
            Entry::Cover(e) => self.cover.push(e),
            Entry::Extra(e) => self.extras.push(e),
        }
    }
    pub fn issue(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = id.checked_add(1).expect("editor IDs exhausted");
        id
    }

    pub fn entries(&self) -> EntryCounts {
        EntryCounts {
            plants: self.plants.len(),
            animals: self.animals.len(),
            dens: self.dens.len(),
            cover: self.cover.len(),
            extras: self.extras.len(),
        }
    }

    /// Whether it holds any entry (extras included).
    pub fn has_entries(&self) -> bool {
        let e = self.entries();
        e.plants + e.animals + e.dens + e.cover + e.extras > 0
    }

    /// The entries that [`apply`] places (extras are not).
    pub fn placeable(&self) -> usize {
        self.plants.len() + self.animals.len() + self.dens.len() + self.cover.len()
    }

    /// Every entry removed, `next_id` kept so no ID is reused.
    pub fn clear_entries(&mut self) {
        self.dens.clear();
        self.animals.clear();
        self.plants.clear();
        self.cover.clear();
        self.extras.clear();
    }
}

/// A lineage by its code name ([`Founder::name`]).
pub fn lineage(name: &str) -> Option<Founder> {
    Founder::ALL.into_iter().find(|f| f.name() == name)
}

/// A plant species by its code name ([`Species::name`]).
pub fn species(name: &str) -> Option<Species> {
    Species::ALL.into_iter().find(|s| s.name() == name)
}

fn face(s: Site) -> [u32; 3] {
    [s.x, s.y, s.z]
}

fn site([x, y, z]: [u32; 3]) -> Site {
    Site { x, y, z }
}

/// **Freeze a world's life into intent**: every pack den, body, egg, stand and ground-cover
/// patch as an entry with a new editor ID from `next_id` (which is advanced; IDs start at 1),
/// and what no edit op places as `extras`. Mode [`Mode::Authored`]; no counts or source (the
/// caller knows them). Reads only.
pub fn freeze(world: &World, flora: &Flora, fauna: &Fauna, next_id: &mut u64) -> Frozen {
    let _ = world;
    let mut ids = BTreeMap::new();
    *next_id = (*next_id).max(1);
    let mut take = || {
        let id = *next_id;
        *next_id += 1;
        id
    };
    let mut out = PopulationIntent { mode: Mode::Authored, ..PopulationIntent::default() };
    let fv = fauna.view();
    let cfg = fauna.config();
    let mut packs: BTreeMap<u64, u64> = BTreeMap::new();
    let social = cubarium_voxel_fauna::social::groups(fauna);
    for group in &social.groups {
        let Some((anchor, den)) = group.grown.iter().find_map(|&id| fauna.den_of(id).map(|den| (id, den))) else { continue };
        let Some(founder) = fv.animal(anchor).and_then(|a| a.founder) else { continue };
        let id = take();
        packs.insert(group.label, id);
        ids.insert(id, RuntimeId::Pack(anchor));
        out.dens.push(DenEntry { id, lineage: founder.name().into(), face: face(den) });
    }
    for a in fv.animals {
        let Some(founder) = a.founder else {
            out.extras.push(Extra {
                id: take(),
                kind: "animal".into(),
                face: face(a.site),
                more: BTreeMap::from([("species".into(), a.species.name().into())]),
            });
            continue;
        };
        let core = cfg.founder(founder).core;
        let stage = if a.attached.is_some() {
            AnimalStage::Rider
        } else if a.body >= core.birth_body {
            AnimalStage::Adult
        } else {
            AnimalStage::Juvenile
        };
        let at = match a.mobility.mode {
            MobilityMode::Fly | MobilityMode::Glide => AnimalAt::Aloft([a.pose.x, a.pose.y_m, a.pose.z]),
            _ => AnimalAt::Face(face(a.site)),
        };
        let cap = core.reserve_of(a.body);
        let fullness = (cap > 0.0).then(|| a.reserve / cap).filter(|f| f.is_finite()).map(|f| f.clamp(0.0, 1.0));
        let id = take();
        ids.insert(id, RuntimeId::Animal(a.id));
        out.animals.push(AnimalEntry {
            id,
            lineage: founder.name().into(),
            stage,
            at,
            heading_rad: if a.pose.heading_rad.is_finite() { a.pose.heading_rad } else { 0.0 },
            fullness,
            pack: social.group_of(a.id).and_then(|group| packs.get(&group).copied()),
        });
    }
    for c in fv.clutches {
        for _ in 0..c.count {
            let id = take();
            ids.insert(id, RuntimeId::Eggs(c.site));
            out.animals.push(AnimalEntry {
                id,
                lineage: c.lineage.name().into(),
                stage: AnimalStage::Egg,
                at: AnimalAt::Face(face(c.site)),
                heading_rad: 0.0,
                fullness: None,
                pack: None,
            });
        }
    }
    let flv = flora.view();
    for s in flv.stands {
        let wood_max = flv.config.species(s.species).wood_max;
        let id = take();
        ids.insert(id, RuntimeId::Plant(s.id));
        out.plants.push(PlantEntry {
            id,
            species: s.species.name().into(),
            face: face(s.site),
            stage: if s.profile_stage >= 1 { PlantStage::Mature } else { PlantStage::Seedling },
            wood_frac: (wood_max > 0.0).then(|| s.wood / wood_max).filter(|f| f.is_finite()),
        });
    }
    // Ground cover: one patch per species and amount, faces in field order.
    let mut patches: BTreeMap<(usize, u64), Vec<[u32; 3]>> = BTreeMap::new();
    for cell in flv.field.sorted() {
        for st in &cell.stocks {
            let wood_max = flv.config.species(st.species).wood_max;
            let area = st.cover * f64::from(cell.faces);
            let amount = if wood_max > 0.0 && area > 0.0 { st.wood / area / wood_max } else { 0.0 };
            patches.entry((st.species.index(), amount.to_bits())).or_default().push(face(cell.site));
        }
    }
    for ((sp, bits), faces) in patches {
        let id = take();
        ids.insert(id, RuntimeId::Cover(Vec::new()));
        out.cover.push(CoverEntry {
            id,
            species: Species::ALL[sp].name().into(),
            faces,
            amount: f64::from_bits(bits),
        });
    }
    // The extras: everything on the ground no edit op lays.
    let num = |v: f64| serde_json::json!(v);
    for g in flv.ground {
        for (kind, amount) in [("log", g.dead_wood), ("litter", g.litter), ("glassfilm", g.film)] {
            if amount > 0.0 {
                out.extras.push(Extra {
                    id: take(),
                    kind: kind.into(),
                    face: face(g.site),
                    more: BTreeMap::from([("amount".into(), num(amount))]),
                });
            }
        }
        if !g.seeds.is_empty() {
            let mut names: Vec<&str> = g.seeds.iter().map(|c| c.species.name()).collect();
            names.sort_unstable();
            names.dedup();
            out.extras.push(Extra {
                id: take(),
                kind: "seed_bank".into(),
                face: face(g.site),
                more: BTreeMap::from([("species".into(), serde_json::json!(names))]),
            });
        }
    }
    for sd in flv.field.seeds_sorted() {
        out.extras.push(Extra {
            id: take(),
            kind: "field_seed".into(),
            face: face(sd.site),
            more: BTreeMap::from([("species".into(), sd.species.name().into())]),
        });
    }
    let mut vine_faces: BTreeMap<u64, usize> = BTreeMap::new();
    for f in flv.cover.iter() {
        *vine_faces.entry(f.owner).or_default() += 1;
    }
    for v in flv.cover.vines() {
        let n = vine_faces.get(&v.id).copied().unwrap_or(0);
        out.extras.push(Extra {
            id: take(),
            kind: "vine".into(),
            face: face(v.root),
            more: BTreeMap::from([("faces".into(), serde_json::json!(n))]),
        });
    }
    for (host, _) in fv.larvae.hosts() {
        let at = match *host {
            cubarium_voxel_fauna::larva::LarvaHost::Stand(id) => flv.stands.iter().find(|s| s.id == id).map(|s| s.site),
            cubarium_voxel_fauna::larva::LarvaHost::Vine(id) => flv.cover.vine(id).map(|v| v.root),
            // RS-RIMLING: a ground-cover patch, at its corner.
            cubarium_voxel_fauna::larva::LarvaHost::Field { anchor, .. } => Some(anchor),
        };
        if let Some(at) = at {
            out.extras.push(Extra { id: take(), kind: "larvae".into(), face: face(at), more: BTreeMap::new() });
        }
    }
    out.next_id = *next_id;
    Frozen { intent: out, ids }
}

/// Frozen intent and its runtime mapping (mapping supplied by MAP-HAND).
pub struct Frozen { pub intent: PopulationIntent, pub ids: BTreeMap<u64, RuntimeId> }

pub fn freeze_around(world: &World, flora: &Flora, fauna: &Fauna, fixed: &PopulationIntent,
    fixed_ids: &BTreeMap<u64, RuntimeId>, next_id: &mut u64) -> Frozen {
    *next_id = (*next_id).max(fixed.next_id);
    let frozen = freeze(world, flora, fauna, next_id);
    let mut out = fixed.clone();
    out.mode = Mode::Authored;
    out.next_id = *next_id;
    // Refusals are authored too. Keep them even though they have no runtime mapping.
    let mut ids = fixed_ids.clone();
    let mut remap = BTreeMap::new();
    let mut by_runtime: BTreeMap<RuntimeId, std::collections::VecDeque<u64>> = BTreeMap::new();
    let mut cover_stands: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
    for (id, runtime) in fixed_ids {
        if let RuntimeId::Cover(v) = runtime { cover_stands.extend(v); continue; }
        by_runtime.entry(runtime.clone()).or_default().push_back(*id);
    }
    for (id, runtime) in &frozen.ids {
        if let Some(old) = by_runtime.get_mut(runtime).and_then(|v| v.pop_front()) { remap.insert(*id, old); }
    }
    for mut entry in frozen.intent.all() {
        let id = entry.id();
        if remap.contains_key(&id) || matches!(frozen.ids.get(&id), Some(RuntimeId::Plant(p)) if cover_stands.contains(p)) { continue; }
        // Field patches have no stand IDs; remove already-authored faces from the new patch.
        if let Entry::Cover(c) = &mut entry {
            c.faces.retain(|f| !fixed.cover.iter().any(|p| p.species == c.species && p.faces.contains(f)) && !fixed.plants.iter().any(|p| p.species == c.species && p.face == *f));
            if c.faces.is_empty() { continue; }
        }
        if let Entry::Animal(a) = &mut entry {
            a.pack = a.pack.map(|p| remap.get(&p).copied().unwrap_or(p));
        }
        if let Some(r) = runtime_for(&frozen.ids, id) { ids.insert(id, r); }
        out.put(entry);
    }
    Frozen { intent: out, ids }
}

fn runtime_for(ids: &BTreeMap<u64, RuntimeId>, id: u64) -> Option<RuntimeId> { ids.get(&id).cloned() }

#[derive(Default)]
pub struct Placed { pub ids: BTreeMap<u64, RuntimeId>, pub refused: Vec<Refusal>, pub approximate: usize }

pub fn place_entries(e: &mut Edit<'_>, entries: &[Entry], packs: &mut BTreeMap<u64, u64>) -> Placed {
    place_entries_watched(e, entries, packs, &()).expect("unwatched placement")
}

/// What an editor ID was placed as in this world. Never saved: runtime IDs differ between
/// foundings.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RuntimeId {
    Plant(u64),
    /// A seed planted in the face's bank.
    Seeds(Site),
    /// The stands a cover patch painted.
    Cover(Vec<u64>),
    /// A den's founding animal, used as its runtime editor handle.
    Pack(u64),
    Animal(u64),
    /// Eggs laid on a face.
    Eggs(Site),
}

/// An entry the placement checks refused; it stays in the intent.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Refusal {
    pub id: u64,
    pub kind: &'static str,
    pub reason: String,
}

/// What [`apply`] made.
pub struct Applied {
    pub world: World,
    pub flora: Flora,
    pub fauna: Fauna,
    pub ids: BTreeMap<u64, RuntimeId>,
    pub refused: Vec<Refusal>,
    /// Entries placed at the nearest stage the edit API offers, not as recorded.
    pub approximate: usize,
}

impl Applied {
    /// The entries placed.
    pub fn applied(&self) -> usize {
        self.ids.len()
    }
}

/// **Place `intent`'s entries on `world`**, on fresh layers of `layers`, through the edit
/// API's checks: plants and cover first, then each den as a [`Group::New`] placement of an
/// bonded adults (then moved onto their authored spots), other bodies, eggs, and
/// riders last (they need their hosts).
/// Nothing is placed for `extras`. The world is moved in and handed back unchanged.
/// `watcher` hears [`FoundingPhase::Placing`] with the entries done, and may stop it.
pub fn apply(
    world: World,
    layers: &LayerConfig,
    intent: &PopulationIntent,
    watcher: &dyn FoundingWatch,
) -> Result<Applied, Cancelled> {
    let (mut flora, mut fauna) = layers.layers();
    crate::habitat::install_heuristics(&mut fauna);
    let placed = place_entries_watched(&mut Edit::new(&world, &mut flora, &mut fauna), &intent.all(), &mut BTreeMap::new(), watcher)?;
    flora.refresh_founder_light(&world);
    Ok(Applied { world, flora, fauna, ids: placed.ids, refused: placed.refused, approximate: placed.approximate })
}

pub(super) fn place_entries_watched(e: &mut Edit<'_>, entries: &[Entry], packs: &mut BTreeMap<u64, u64>, watcher: &dyn FoundingWatch) -> Result<Placed, Cancelled> {
    let mut intent = PopulationIntent::default();
    intent.next_id = entries.iter().map(Entry::id).max().unwrap_or(0).saturating_add(1).max(1);
    for entry in entries { intent.put(entry.clone()); }
    let mut ids = BTreeMap::new();
    let mut refused = Vec::new();
    let mut approximate = 0;
    let mut done = 0u32;
    let step = |done: &mut u32| -> Result<(), Cancelled> {
        watcher.progress(FoundingPhase::Placing, *done);
        *done += 1;
        if watcher.go_on() { Ok(()) } else { Err(Cancelled) }
    };
        for p in &intent.plants {
            step(&mut done)?;
            let Some(sp) = species(&p.species) else {
                refused.push(Refusal { id: p.id, kind: "plant", reason: format!("unknown species `{}`", p.species) });
                continue;
            };
            let at = site(p.face);
            if let Some(frac) = p.wood_frac.filter(|_| p.stage != PlantStage::Seed) {
                let (made, _) = e.paint(Cover::Stand(sp), &[at], frac);
                if let Some(&id) = made.first() {
                    ids.insert(p.id, if e.flora.view().field.cell_at(at).is_some_and(|c| c.stock(sp).is_some()) { RuntimeId::Cover(Vec::new()) } else { RuntimeId::Plant(id) });
                    continue;
                }
            }
            match e.place_plant(sp, At::Face { x: at.x, y: at.y, z: at.z }, p.stage) {
                Ok(placed) => {
                    if p.wood_frac.is_some() && p.stage != PlantStage::Seed {
                        approximate += 1;
                    }
                    ids.insert(p.id, match placed {
                        PlantPlaced::Stand { id } => if e.flora.view().field.cell_at(at).is_some_and(|c| c.stock(sp).is_some()) { RuntimeId::Cover(Vec::new()) } else { RuntimeId::Plant(id) },
                        PlantPlaced::Seeds { site, .. } => RuntimeId::Seeds(site),
                    });
                }
                Err(reason) => refused.push(Refusal { id: p.id, kind: "plant", reason }),
            }
        }
        for c in &intent.cover {
            step(&mut done)?;
            let Some(sp) = species(&c.species) else {
                refused.push(Refusal { id: c.id, kind: "cover", reason: format!("unknown species `{}`", c.species) });
                continue;
            };
            let faces: Vec<Site> = c.faces.iter().copied().map(site).collect();
            let (made, no) = e.paint(Cover::Stand(sp), &faces, c.amount);
            if let Some((_, why)) = no.first() {
                refused.push(Refusal {
                    id: c.id,
                    kind: "cover",
                    reason: format!("{} of {} faces refused: {why}", no.len(), faces.len()),
                });
            }
            if !made.is_empty() {
                let made = made.into_iter().filter(|id| e.flora.view().stands.iter().any(|s| s.id == *id)).collect();
                ids.insert(c.id, RuntimeId::Cover(made));
            }
        }
        let spot = |at: AnimalAt| match at {
            AnimalAt::Face([x, y, z]) => At::Face { x, y, z },
            AnimalAt::Aloft([x_m, y_m, z_m]) => At::Point { x_m, y_m, z_m, aloft: true },
        };
        let mut placed_bodies: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
        for d in &intent.dens {
            step(&mut done)?;
            let Some(founder) = lineage(&d.lineage) else {
                refused.push(Refusal { id: d.id, kind: "den", reason: format!("unknown lineage `{}`", d.lineage) });
                continue;
            };
            let adults: Vec<_> = intent.animals.iter()
                .filter(|a| a.pack == Some(d.id) && a.stage == AnimalStage::Adult && a.lineage == d.lineage)
                .collect();
            let heading = adults.first().map_or(0.0, |a| a.heading_rad);
            let size = (!adults.is_empty()).then_some(adults.len());
            let core = e.fauna.config().founder(founder).core;
            let mut stores = crate::habitat::founder_arrival(&e.fauna.config().founding);
            stores.body = stores.body.max(core.birth_body / core.body_max);
            match crate::habitat::found_group_at(e.world, e.fauna, founder, site(d.face), stores, size, heading) {
                Ok(members) => {
                    packs.insert(d.id, members[0]);
                    ids.insert(d.id, RuntimeId::Pack(members[0]));
                    for (entry, id) in adults.into_iter().zip(members) {
                        ids.insert(entry.id, RuntimeId::Animal(id));
                        placed_bodies.insert(entry.id);
                        if let Some(fullness) = entry.fullness {
                            e.fauna.set_reserve_fraction(id, fullness.clamp(0.0, 1.0));
                        }
                        let stomach = entry.fullness.unwrap_or(e.fauna.config().founding.arrival_stomach);
                        e.fauna.set_arrival_stomach(id, stomach);
                        e.fauna.body_mut(id).pose.heading_rad = entry.heading_rad;
                        if entry.at != AnimalAt::Face(d.face) && e.move_animal(id, spot(entry.at)).is_err() {
                            approximate += 1;
                        }
                    }
                }
                Err(reason) => refused.push(Refusal { id: d.id, kind: "den", reason }),
            }
        }
        let order = |a: &AnimalEntry| match a.stage {
            AnimalStage::Adult | AnimalStage::Juvenile => 0,
            AnimalStage::Egg => 1,
            AnimalStage::Rider => 2,
        };
        let mut bodies: Vec<&AnimalEntry> = intent.animals.iter().filter(|a| !placed_bodies.contains(&a.id)).collect();
        bodies.sort_by_key(|a| order(a));
        for a in bodies {
            step(&mut done)?;
            let Some(founder) = lineage(&a.lineage) else {
                refused.push(Refusal { id: a.id, kind: "animal", reason: format!("unknown lineage `{}`", a.lineage) });
                continue;
            };
            let group = match a.pack {
                None => Group::Auto,
                Some(den) => match packs.get(&den) {
                    Some(p) => Group::Join(*p),
                    _ => {
                        refused.push(Refusal {
                            id: a.id,
                            kind: "animal",
                            reason: format!("its pack's den (editor id {den}) was not placed"),
                        });
                        continue;
                    }
                },
            };
            let spec = BodySpec {
                stage: a.stage.body_stage(),
                fullness: a.fullness,
                stomach: None,
                group,
                heading_rad: a.heading_rad,
                ..BodySpec::default()
            };
            match e.place_animal(founder, spot(a.at), spec) {
                Ok(FaunaPlaced::Body { id, .. }) => {
                    if matches!(a.stage, AnimalStage::Juvenile | AnimalStage::Rider) {
                        approximate += 1;
                    }
                    ids.insert(a.id, RuntimeId::Animal(id));
                }
                Ok(FaunaPlaced::Eggs { site, .. }) => {
                    ids.insert(a.id, RuntimeId::Eggs(site));
                }
                Err(reason) => refused.push(Refusal { id: a.id, kind: "animal", reason }),
            }
        }
    Ok(Placed { ids, refused, approximate })
}

/// **`P#`**: the document's JSON with sorted keys and entry lists sorted by ID.
pub fn digest(intent: &PopulationIntent) -> String {
    digest_value(&serde_json::to_value(intent).expect("an intent serialises"))
}

/// Hash the fields actually present in a document, before serde inserts defaults.
pub fn digest_value(value: &serde_json::Value) -> String {
    cubarium_voxel::map::digest::population(value)
}

/// Accept canonical document hashes and legacy struct-order hashes, including an
/// older struct schema missing fields that today's parser fills with defaults.
pub fn matches_digest(value: &serde_json::Value, intent: &PopulationIntent, want: &str) -> bool {
    if digest_value(value) == want { return true; }
    let mut i = intent.clone();
    i.dens.sort_by_key(|e| e.id);
    i.animals.sort_by_key(|e| e.id);
    i.plants.sort_by_key(|e| e.id);
    i.cover.sort_by_key(|e| e.id);
    i.extras.sort_by_key(|e| e.id);
    let raw = cubarium_voxel::map::digest::sorted_population(value);
    cubarium_voxel::map::digest::legacy_matches(DIGEST_DOMAIN, &i, &raw, want)
}

/// **Read a map's `population_intent`**, refusing by name an unknown version, lineage or
/// species, an editor ID that is zero, repeated or not below `next_id`, and a body whose
/// pack names no den.
pub fn parse(value: &serde_json::Value) -> Result<PopulationIntent, String> {
    let version = value.get("version").and_then(serde_json::Value::as_u64);
    if version != Some(u64::from(VERSION)) {
        return Err(format!("population_intent: unsupported version {}", value.get("version").unwrap_or(&serde_json::Value::Null)));
    }
    let intent: PopulationIntent =
        serde_json::from_value(value.clone()).map_err(|e| format!("population_intent: {e}"))?;
    let mut seen = std::collections::BTreeSet::new();
    let mut id = |id: u64| -> Result<(), String> {
        if id == 0 || id >= intent.next_id || !seen.insert(id) {
            return Err(format!("population_intent: editor id {id} is zero, repeated or not below next_id {}", intent.next_id));
        }
        Ok(())
    };
    let lin = |name: &str| lineage(name).map(|_| ()).ok_or_else(|| format!("population_intent: unknown lineage `{name}`"));
    let spc = |name: &str| species(name).map(|_| ()).ok_or_else(|| format!("population_intent: unknown species `{name}`"));
    for d in &intent.dens {
        id(d.id)?;
        lin(&d.lineage)?;
    }
    for a in &intent.animals {
        id(a.id)?;
        lin(&a.lineage)?;
        if let Some(p) = a.pack
            && !intent.dens.iter().any(|d| d.id == p)
        {
            return Err(format!("population_intent: animal {} names pack {p}, which is no den", a.id));
        }
    }
    for p in &intent.plants {
        id(p.id)?;
        spc(&p.species)?;
    }
    for c in &intent.cover {
        id(c.id)?;
        spc(&c.species)?;
    }
    for x in &intent.extras {
        id(x.id)?;
    }
    if let Some(counts) = &intent.counts {
        for name in counts.keys() {
            lin(name)?;
        }
    }
    Ok(intent)
}

#[cfg(test)]
#[path = "intent_tests.rs"]
mod tests;

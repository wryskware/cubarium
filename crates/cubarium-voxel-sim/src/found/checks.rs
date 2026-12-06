//! **The map editor's founding checks** (plan §5, contract §2): the founding's own gates
//! read one by one as rows a list can show, never as a refusal. Two tiers:
//!
//! - [`quick`]: the world as it stands — declarations, the water books, displaced water,
//!   and the lake against the recipe's bar (read on the standing water, nothing settled).
//! - [`background`]: the walk route, dark food, terrain food per lineage, the founding faces
//!   per lineage, and the acceptance check on the life placed. Stoppable between checks
//!   ([`CheckWatch`]'s `go_on`), rows posted as each check finishes.
//!
//! Errors break the map or a placement; expectations say what the founding would say, as
//! predictions. Both read a frozen world and write nothing.

use cubarium_voxel::World;
use cubarium_voxel_fauna::{Fauna, Founder};
use cubarium_voxel_flora::Flora;
use cubarium_voxel::registry::{Range, Registry, Row};
use serde::{Deserialize, Serialize};

use super::{LayerConfig, TerrainRejection};
use crate::habitat::{self, FoundingWatch};

/// **The map editor's life and check timings** (`map_life.*`, contract §2 and §6 item 5):
/// when the check worker starts each tier after the last edit, and how many placement tries
/// Populate makes. Session settings, not ecology: nothing here reaches a rule.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EditorLifeConfig {
    /// Milliseconds after the last revision change before the quick tier runs.
    pub checks_debounce_ms: u64,
    /// Milliseconds after the last revision change before the background tier starts by
    /// itself ("Run checks" starts it at once).
    pub checks_background_debounce_ms: u64,
    /// Placement tries Populate makes on the editor's water ([`super::place_life`]).
    pub populate_tries: usize,
    /// Maximum retained removal rows, one per editor transaction.
    pub removed_rows_max: usize,
}

impl Default for EditorLifeConfig {
    fn default() -> Self {
        Self { checks_debounce_ms: 250, checks_background_debounce_ms: 1500, populate_tries: super::PLACEMENT_TRIES, removed_rows_max: 64 }
    }
}

/// The `map_life.*` rows.
pub fn registry() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let rows = vec![
            Row::new("map_life.removed_rows_max", "count", Range::nonneg(), "map editor: retained removed-life transaction rows"),
            Row::new("map_life.checks_debounce_ms", "ms", Range::nonneg(),
                "map editor: quiet time after the last edit before the quick checks run"),
            Row::new("map_life.checks_background_debounce_ms", "ms", Range::nonneg(),
                "map editor: quiet time after the last edit before the background checks start by themselves"),
            Row::new("map_life.populate_tries", "count", Range::at_least(1.0),
                "map editor: placement tries Populate makes on the editor's water"),
        ];
        Registry::new("map_life", rows, vec![], vec![])
    })
}

/// Human names for row text; lineage codes remain in subjects and saved intent.
pub fn display(f: Founder) -> &'static str {
    match f { Founder::Chorister => "Veilhound", _ => f.name() }
}
pub fn row_message(message: impl AsRef<str>) -> String {
    message.as_ref().replace(Founder::Chorister.name(), display(Founder::Chorister))
}

/// Geometry computed off-loop. Population changes and water ticks do not age it.
#[derive(Clone, Default)]
pub struct RouteCache {
    pub t: u64,
    pub water: u64,
    pub tick: u64,
    pub faces: [Option<std::sync::Arc<rustc_hash::FxHashSet<cubarium_voxel_flora::Site>>>; Founder::COUNT],
    pub components: [Option<std::sync::Arc<rustc_hash::FxHashMap<cubarium_voxel_flora::Site, usize>>>; Founder::COUNT],
    pub prey: [Option<std::sync::Arc<rustc_hash::FxHashSet<usize>>>; Founder::COUNT],
}

/// The tier a row came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Quick,
    Background,
}

impl Tier {
    pub fn name(self) -> &'static str {
        match self {
            Tier::Quick => "quick",
            Tier::Background => "background",
        }
    }
}

/// The list group a row is shown in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// Breaks the map or a placement.
    Errors,
    /// What the founding would say: a prediction, not a refusal.
    Expectations,
    /// Life an edit deleted.
    Removed,
}

impl Group {
    pub fn name(self) -> &'static str {
        match self {
            Group::Errors => "errors",
            Group::Expectations => "expectations",
            Group::Removed => "removed",
        }
    }
}

/// What a row is about.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Subject {
    pub editor_id: Option<u64>,
    pub lineage: Option<String>,
    pub species: Option<String>,
}

/// **One check's finding.**
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CheckRow {
    pub tier: Tier,
    /// The check's name (contract §2's list).
    pub check: String,
    pub group: Group,
    pub message: String,
    /// Where to fly to, voxels.
    pub at: Option<[f64; 3]>,
    pub subject: Option<Subject>,
}

impl CheckRow {
    fn new(tier: Tier, check: &str, group: Group, message: String) -> Self {
        Self { tier, check: check.into(), group, message: row_message(message), at: None, subject: None }
    }

    fn lineage(mut self, founder: Founder) -> Self {
        self.subject = Some(Subject { lineage: Some(founder.name().into()), ..Subject::default() });
        self
    }
}

/// A run stopped by its watcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

/// **Someone following a background run**: told each check as it starts, and asked through
/// [`FoundingWatch::go_on`] between checks (and between lineages inside one).
pub trait CheckWatch: FoundingWatch {
    fn check(&self, _name: &str, _k: usize, _of: usize) {}
}

impl CheckWatch for () {}

/// The voxel centre of a cell, for a row's `at`.
fn centre((x, y, z): (u32, u32, u32)) -> [f64; 3] {
    [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5]
}

/// The declared geometry that does not hold on this terrain: a raised lake whose basin no
/// longer closes, a spring or outlet cell inside solid ground.
fn declaration_rows(world: &World) -> Vec<CheckRow> {
    let mut out = Vec::new();
    let lakes = &world.config().raised_lakes;
    for (lake, extent) in lakes.iter().zip(cubarium_voxel::raised::extents(world)) {
        if extent.is_none() {
            let mut row = CheckRow::new(
                Tier::Quick,
                "declaration",
                Group::Errors,
                format!("the raised lake at {:?} holds no basin on this terrain", lake.cell()),
            );
            row.at = Some(centre(lake.cell()));
            out.push(row);
        }
    }
    let view = world.view();
    for (name, cell) in [("spring", world.spring_cell()), ("outlet", world.outlet_cell())] {
        if let Some((x, y, z)) = cell
            && view.is_solid(i64::from(x), y, z)
        {
            let mut row = CheckRow::new(
                Tier::Quick,
                "declaration",
                Group::Errors,
                format!("the {name} cell ({x}, {y}, {z}) is inside solid ground"),
            );
            row.at = Some(centre((x, y, z)));
            out.push(row);
        }
    }
    out
}

/// **The quick tier** on `world` as it stands: declarations that do not hold, the water
/// books open beyond rounding, water displaced to nowhere, and the lake against the
/// recipe's bar ([`super::lake_gate`], read on the standing water: a world that holds no
/// water is not read).
pub fn quick(world: &World) -> Vec<CheckRow> {
    let mut out = declaration_rows(world);
    let view = world.view();
    let total = view.total_water_m3();
    let residual = view.water_residual() + view.atmosphere_residual();
    if !(residual.abs() <= 1e-9 * total.abs().max(1.0)) {
        out.push(CheckRow::new(
            Tier::Quick,
            "books",
            Group::Errors,
            format!("the water books are open by {residual:.3e} m³ of {total:.3} m³"),
        ));
    }
    let displaced = view.ledger.displaced_out;
    if displaced > 0.0 {
        out.push(CheckRow::new(
            Tier::Quick,
            "displaced_out",
            Group::Errors,
            format!("{displaced:.4} m³ of water was displaced to nowhere by terrain edits"),
        ));
    }
    if total > 0.0
        && let Some(why) = super::lake_gate(world)
    {
        out.push(CheckRow::new(
            Tier::Quick,
            "lake_size",
            Group::Expectations,
            format!("a drawn seed would be redrawn for its lake: {why}"),
        ));
    }
    out
}

fn expectation(check: &str, why: &TerrainRejection) -> CheckRow {
    CheckRow::new(Tier::Background, check, Group::Expectations, format!("founding would refuse this terrain: {why}"))
}

/// The background tier's checks, in order.
pub const BACKGROUND: [&str; 6] = ["walk_route", "dark_food", "terrain_food", "founding_faces", "dens", "acceptance"];

/// **The background tier** on a frozen world and its layers: the walk route round the world,
/// dark food habitat (when capgnawers are wanted), terrain food per wanted lineage, the
/// founding faces per wanted walking lineage, and the acceptance check on the life placed
/// (skipped with an expectation row when none is). `counts` is the founding table before
/// scaling by the land, as [`super::place_life`] takes it. Each row is posted as its check
/// finishes; a stop between checks returns [`Cancelled`] with the rows already posted.
#[allow(clippy::too_many_arguments)]
pub fn background(
    world: &World,
    flora: &Flora,
    fauna: &Fauna,
    layers: &LayerConfig,
    counts: [usize; Founder::COUNT],
    watch: &dyn CheckWatch,
    post: &mut dyn FnMut(CheckRow),
) -> Result<(), Cancelled> {
    background_cached(world, flora, fauna, layers, counts, &super::intent::PopulationIntent::default(), watch, post).map(|_| ())
}

#[allow(clippy::too_many_arguments)]
pub fn background_cached(world: &World, flora: &Flora, fauna: &Fauna, layers: &LayerConfig,
    counts: [usize; Founder::COUNT], intent: &super::intent::PopulationIntent,
    watch: &dyn CheckWatch, post: &mut dyn FnMut(CheckRow),
) -> Result<RouteCache, Cancelled> {
    let mut cache = RouteCache { tick: world.tick(), ..Default::default() };
    let of = BACKGROUND.len();
    let begin = |k: usize| -> Result<(), Cancelled> {
        if !watch.go_on() {
            return Err(Cancelled);
        }
        watch.check(BACKGROUND[k], k, of);
        Ok(())
    };
    let go_on = || if watch.go_on() { Ok(()) } else { Err(Cancelled) };
    let sites = habitat::support_sites(world);
    let scale = habitat::land_scale(&layers.fauna.founding, habitat::land_m2(world, &sites));
    let wanted = habitat::scaled_founder_counts(&layers.fauna, counts, scale);

    begin(0)?;
    if let Some(why) = super::walk_gate(world, &sites) {
        post(expectation("walk_route", &why));
    }

    begin(1)?;
    if let Some(why) = super::dark_food_gate(world, &sites, layers, counts) {
        post(expectation("dark_food", &why).lineage(Founder::Capgnawer));
    }

    begin(2)?;
    for founder in Founder::ALL {
        if counts[founder.index()] == 0 {
            continue;
        }
        go_on()?;
        let mut one = [0; Founder::COUNT];
        one[founder.index()] = counts[founder.index()];
        if let Some(why) = super::terrain_food_gate(world, &sites, layers, one) {
            post(expectation("terrain_food", &why).lineage(founder));
        }
    }

    begin(3)?;
    let view = world.view();
    for founder in Founder::ALL {
        let phys = layers.fauna.founder(founder);
        if wanted[founder.index()] == 0 && !intent.animals.iter().any(|a| super::intent::lineage(&a.lineage) == Some(founder))
            && !intent.dens.iter().any(|a| super::intent::lineage(&a.lineage) == Some(founder)) {
            continue;
        }
        go_on()?;
        let faces = cubarium_voxel_fauna::founding_faces(&view, phys, layers.fauna.founding.clearance_margin_m);
        cache.faces[founder.index()] = Some(std::sync::Arc::new(faces.iter().copied().collect()));
        if faces.is_empty() {
            post(
                CheckRow::new(
                    Tier::Background,
                    "founding_faces",
                    Group::Expectations,
                    format!("no face a {} founder could stand on and move from", display(founder)),
                )
                .lineage(founder),
            );
        }
    }

    begin(4)?;
    for founder in Founder::ALL {
        if cache.faces[founder.index()].is_none() { continue; }
        go_on()?;
        let (map, prey) = habitat::prey_components(world, fauna, founder);
        cache.components[founder.index()] = Some(std::sync::Arc::new(map.faces.iter().copied().zip(map.components.iter().copied()).collect()));
        cache.prey[founder.index()] = Some(std::sync::Arc::new(prey.keys().copied().collect()));
    }
    for den in &intent.dens {
        for row in placement_rows(world, flora, fauna, &super::intent::Entry::Den(den.clone()), Some(&cache)) {
            if row.check == "den" { post(CheckRow { tier: Tier::Background, check: "dens".into(), ..row }); }
        }
    }

    begin(5)?;
    let (fv, av) = (flora.view(), fauna.view());
    if fv.stands.is_empty() && fv.field.is_empty() && av.animals.is_empty() && av.clutches.is_empty() {
        post(CheckRow::new(
            Tier::Background,
            "acceptance",
            Group::Expectations,
            "acceptance not judged: no life is placed".into(),
        ));
        return Ok(cache);
    }
    let verdict = habitat::accept(world, flora, fauna, wanted);
    for founder in Founder::ALL {
        let l = &verdict.lineages[founder.index()];
        if l.accepted {
            continue;
        }
        let mut why: Vec<String> = Vec::new();
        if l.placed < l.wanted {
            why.push(format!("{} of {} placed", l.placed, l.wanted));
        }
        if l.stranded > 0 {
            why.push(format!("{} off the route map", l.stranded));
        }
        for c in l.components.iter().filter(|c| !c.habitable) {
            why.push(format!(
                "component {} holds {:.3} food for {} founder(s) needing {:.3}",
                c.component,
                c.food.stock,
                c.founders,
                l.accept_hours * l.upkeep_per_h * c.founders as f64
            ));
        }
        post(
            CheckRow::new(
                Tier::Background,
                "acceptance",
                Group::Expectations,
                format!("the acceptance check would refuse the {}: {}", display(founder), why.join("; ")),
            )
            .lineage(founder),
        );
    }
    Ok(cache)
}

/// Inline expectations read cached geometry and the den's local shelter only.
pub fn placement_rows(world: &World, flora: &Flora, fauna: &Fauna, entry: &super::intent::Entry,
    cache: Option<&RouteCache>) -> Vec<CheckRow> {
    use super::intent::{Entry, lineage};
    let founder = match entry { Entry::Animal(a) => lineage(&a.lineage), Entry::Den(d) => lineage(&d.lineage), _ => None };
    let Some(founder) = founder else {
        return if cache.is_none() { vec![CheckRow { tier:Tier::Quick,check:"route_pending".into(),group:Group::Expectations,
            message:"route checks run when editing pauses".into(),at:entry.face().map(|f| f.map(f64::from)),subject:Some(Subject { editor_id:Some(entry.id()),species:Some(entry.code().into()),lineage:None }) }] } else { Vec::new() };
    };
    let mut rows = Vec::new();
    let check = if matches!(entry, Entry::Den(_)) { "den" } else { "place" };
    let subject = Some(Subject { editor_id: Some(entry.id()), lineage: Some(founder.name().into()), species: None });
    let at = entry.face().map(|f| f.map(|v| f64::from(v) + 0.5));
    let mut row = |check: &str, message: String| rows.push(CheckRow { tier: Tier::Quick, check: check.into(), group: Group::Expectations, message, at, subject: subject.clone() });
    let Some(cache) = cache.filter(|c| c.faces[founder.index()].is_some()) else {
        row("route_pending", "route checks run when editing pauses".into());
        return rows;
    };
    if let Some([x,y,z]) = entry.face() {
        let site = cubarium_voxel_flora::Site { x,y,z };
        if !cache.faces[founder.index()].as_ref().unwrap().contains(&site) {
            row(check, format!("this {} is outside its lineage's founding faces", display(founder)));
        }
        if matches!(entry, Entry::Den(_)) {
            let comp = cache.components[founder.index()].as_ref().and_then(|m| m.get(&site));
            if !comp.is_some_and(|c| cache.prey[founder.index()].as_ref().is_some_and(|p| p.contains(c))) {
                row("den", format!("this {} den's walking component holds no prey (as of tick {})", display(founder), cache.tick));
            }
            let phys = fauna.config().founder(founder);
            if let Some(t) = phys.pack.filter(|_| phys.social.is_some()) {
                let choice = cubarium_voxel_fauna::den_quality(&world.view(), flora.config().species(cubarium_voxel_flora::Species::Glowcap), site, &t).choice;
                if choice == cubarium_voxel_fauna::DenChoice::FoundingPoint { row("den", format!("this {} den is on open ground", display(founder))); }
            }
        }
    }
    rows
}

#[cfg(test)]
#[path = "checks_tests.rs"]
mod tests;

//! Headless P1 manager: `colony=SPEC.toml`; census columns use the `settlement_` prefix
//! (the existing `colony_` columns describe the wild tree colonies).
//!
//! Spec: `[spawn]` has `at_min`, `count`, `center_m = [x,z]`, `radius_m`, `spacing_m`.
//! Optional `[store]` has `offset_m = [dx,dz]`, `capacity_items`: a dev-placed store at spawn.
//! `[rule]` has `kind = "greedy"`, `radius_m`, `max_orders_per_min`, `max_open_orders`,
//! `targets = { fruit = N, wood = N, stone = N, spoil = N }` (store item units).
//! `[[grant]]` has `at_min`, `offset_m` and `stock` in CONTRACT's Stock serde format.
//! `[[blueprint]]` has `at_min`, `kind`, `origin` (absolute cells), `capacity_items`, and
//! `cells = [{ cell = [x,y,z], material = "Wall", key = { cells = 2 }, qty = N }]`.
//! Omit blueprint cells to build the normal game template. A counted recipe uses
//! `[[order]]` with `at_min`, station `origin = [x,y,z]`, `kind = "grill" | "workbench"`, and `count`.
//! All scenario quantities are explicit inputs; sim costs/units remain the registered
//! `fauna.settlement.*` knobs. Templates/looks are supplied as data, never chosen here.
//!
//! Events run once, at absolute sim minutes; a load/resume skips events at or before its
//! checkpoint. Counters start anew at `settlement_tally_from_min` on load, while stocks,
//! deaths and ledgers remain cumulative world books. A fresh run executes minute-zero events.
//! The manager only designates. Stub jobs remain open and show `ready=0`, never fake work.

use std::collections::{BTreeMap, BTreeSet};

use cubarium_voxel::Material;
use cubarium_voxel_fauna::{Departure, Founder, TICK_HZ};
use cubarium_voxel_flora::Site;
use cubarium_voxel_sim::{Sim, colony, colony_start, edit::At, staged::Residuals};
use serde::Deserialize;

use colony::{BuildingKind, DesignationKind, Item, Job, JobKind, LotKey, Outcome, Phase, Status, Stock};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    spawn: Spawn,
    store: Option<Store>,
    rule: Rule,
    #[serde(default, rename = "grant")]
    grants: Vec<Grant>,
    #[serde(default, rename = "blueprint")]
    blueprints: Vec<Blueprint>,
    #[serde(default, rename = "order")]
    orders: Vec<Order>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spawn {
    /// Absolute sim minute.
    at_min: u64,
    count: usize,
    /// Centre on the horizontal plane, metres; x wraps.
    center_m: [f64; 2],
    /// Search radius, metres.
    radius_m: f64,
    /// Minimum separation between spawn positions, metres.
    spacing_m: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Store {
    /// Offset from spawn.center_m, metres in x/z.
    offset_m: [f64; 2],
    capacity_items: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RuleKind {
    Greedy,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    kind: RuleKind,
    radius_m: f64,
    max_orders_per_min: usize,
    max_open_orders: usize,
    /// Desired store stocks, in the registered item units. No repeated grants to top up.
    targets: BTreeMap<Item, f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    at_min: u64,
    offset_m: [f64; 2],
    stock: Stock,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Blueprint {
    at_min: u64,
    kind: BuildingKind,
    origin: colony::Cell,
    #[serde(default)]
    capacity_items: f64,
    #[serde(default)]
    cells: Vec<BlueprintCell>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Order {
    at_min: u64,
    kind: BuildingKind,
    origin: colony::Cell,
    count: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlueprintCell {
    cell: colony::Cell,
    material: Material,
    key: LotKey,
    qty: f64,
}

fn nonnegative(x: f64) -> bool {
    x.is_finite() && x >= 0.0
}

impl Spec {
    fn validate(&self, sim: &Sim) {
        let s = &self.spawn;
        assert!(s.count > 0 && s.center_m.iter().all(|x| x.is_finite()), "colony spawn: count/centre");
        assert!(nonnegative(s.radius_m) && nonnegative(s.spacing_m), "colony spawn: radius/spacing");
        let r = &self.rule;
        assert!(
            nonnegative(r.radius_m) && r.max_orders_per_min > 0 && r.max_open_orders > 0,
            "colony rule: radius/order caps"
        );
        for (item, n) in &r.targets {
            assert!(
                matches!(item, Item::Fruit | Item::Wood | Item::Stone | Item::Spoil) && nonnegative(*n),
                "colony greedy target: {item:?}={n}"
            );
        }
        if let Some(s) = &self.store {
            assert!(
                s.offset_m.iter().all(|x| x.is_finite()) && nonnegative(s.capacity_items),
                "colony store: offset/capacity"
            );
        }
        for g in &self.grants {
            assert!(g.at_min >= s.at_min && g.offset_m.iter().all(|x| x.is_finite()), "colony grant: minute/offset");
            g.stock.validate().expect("colony grant stock");
            // Parcels need the actual flora config for grant booking; the dev grant API
            // currently uses defaults. Keep this harness to parcel-free grants.
            assert!(
                !matches!(&g.stock, Stock::Cells { parcels, .. } if !parcels.is_empty()),
                "colony grants: dug parcels must come from digging"
            );
        }
        let c = sim.world().config();
        let in_world = |p: colony::Cell| p[0] < c.width && p[1] < c.height && p[2] < c.depth;
        for o in &self.orders {
            assert!(o.at_min >= s.at_min && in_world(o.origin) && o.count > 0 && matches!(o.kind, BuildingKind::Grill | BuildingKind::Workbench), "invalid station order");
        }
        for b in &self.blueprints {
            assert!(
                b.at_min >= s.at_min && in_world(b.origin) && nonnegative(b.capacity_items),
                "colony blueprint: minute/origin/capacity"
            );

            let mut cells = BTreeSet::new();
            for cell in &b.cells {
                assert!(
                    in_world(cell.cell) && cells.insert(cell.cell) && cell.material.is_solid() && nonnegative(cell.qty),
                    "colony blueprint: cell/material/cost"
                );
            }
        }
    }
}

fn distance(a: [f64; 2], b: [f64; 2], ring: f64) -> f64 {
    let dx = (a[0] - b[0]).rem_euclid(ring);
    dx.min(ring - dx).hypot(a[1] - b[1])
}

fn position(sim: &Sim, s: Site) -> [f64; 3] {
    let v = sim.world().config().voxel_m;
    [(f64::from(s.x) + 0.5) * v, f64::from(s.y + 1) * v, (f64::from(s.z) + 0.5) * v]
}

fn top(sim: &Sim, x: i64, z: u32) -> Option<Site> {
    let c = sim.world().config();
    if z >= c.depth {
        return None;
    }
    let view = sim.world().view();
    let s = cubarium_voxel_flora::highest_support(&view, x, z)?;
    (s.y + 1 < c.height && view.free[c.index(i64::from(s.x), s.y + 1, s.z)] <= 1e-6).then_some(s)
}

fn designate(sim: &mut Sim, kind: DesignationKind) {
    let tick = sim.fauna().tick();
    let dots = sim.fauna().config().settlement.orders.normal_dots();
    let mut state = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
    let id = state.ids.take();
    // ORDERS-SIM-A: the quick's orders open at once (a dev placement), normal dots.
    state.designations.push(colony::Designation::new(id, kind, tick, dots, colony::Delivery::Instant));
}

struct Manager {
    spec: Spec,
    placed: bool,
    anchor: Option<[f64; 2]>,
    grants_done: Vec<bool>,
    blueprints_done: Vec<bool>,
    orders_done: Vec<bool>,
}

impl Manager {
    fn from_args(args: &[String], sim: &Sim, minute: u64, loaded: bool) -> Option<Self> {
        let path = args.iter().find_map(|a| a.strip_prefix("colony="))?;
        assert!(
            !args.iter().any(|a| a.starts_with("colonists=") || a == "colony_quick=1"),
            "colony= owns spawning; use it separately from colonists=/colony_quick=1"
        );
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("colony={path}: {e}"));
        let spec: Spec = toml::from_str(&text).unwrap_or_else(|e| panic!("colony={path}: {e}"));
        spec.validate(sim);
        let past = |at| loaded && minute >= at;
        let placed = past(spec.spawn.at_min);
        let anchor = placed.then_some(spec.spawn.center_m);
        let grants_done = spec.grants.iter().map(|g| past(g.at_min)).collect();
        let orders_done = spec.orders.iter().map(|o| past(o.at_min)).collect();
        let blueprints_done = spec.blueprints.iter().map(|b| past(b.at_min)).collect();
        eprintln!("colony_manager: {path}; tally window begins minute {minute}; past events skipped={loaded}");
        Some(Self {
            spec,
            placed,
            anchor,
            grants_done,
            blueprints_done,
            orders_done,
        })
    }

    fn place(&mut self, sim: &mut Sim) {
        let s = &self.spec.spawn;
        let c = sim.world().config().clone();
        let ring = f64::from(c.width) * c.voxel_m;
        let mut faces = Vec::new();
        for z in 0..c.depth {
            for x in 0..c.width {
                let p = [(f64::from(x) + 0.5) * c.voxel_m, (f64::from(z) + 0.5) * c.voxel_m];
                let d = distance(p, s.center_m, ring);
                if let Some(site) = top(sim, i64::from(x), z) {
                    faces.push((d, site));
                }
            }
        }
        faces.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1.x, a.1.z).cmp(&(b.1.x, b.1.z))));
        // COLONY-REACH-GATES: every colonist on one walking component: the largest among the
        // faces within the radius that fits them all, else the world's largest (its faces
        // nearest the centre, past the radius).
        let walk = sim.colonist_walk();
        let near: Vec<Site> = faces.iter().filter(|f| f.0 <= s.radius_m).map(|f| f.1).collect();
        let ground = colony_start::choose(&walk, &near, s.count, s.spacing_m, ring);
        let faces: Vec<(f64, Site)> = match ground {
            Some(g) => faces.into_iter().filter(|f| (!g.near || f.0 <= s.radius_m) && g.holds(&walk, f.1)).collect(),
            None => faces.into_iter().filter(|f| f.0 <= s.radius_m).collect(),
        };
        if let Some(g) = ground {
            eprintln!(
                "colony_manager: the colony's ground: a walking component of {} nodes ({})",
                g.size,
                if g.near { "the largest within the radius that fits them" } else { "none within the radius fits them: the world's largest" }
            );
        }
        drop(walk);
        let mut placed = Vec::new();
        for (_, site) in faces {
            let p = position(sim, site);
            let p2 = [p[0], p[2]];
            if placed.iter().any(|&q| distance(p2, q, ring) < s.spacing_m) {
                continue;
            }
            if sim
                .spawn_colonist(
                    At::Face {
                        x: site.x,
                        y: site.y,
                        z: site.z,
                    },
                    0.0,
                )
                .is_ok()
            {
                placed.push(p2);
                if placed.len() == s.count {
                    break;
                }
            }
        }
        assert_eq!(placed.len(), s.count, "colony manager: insufficient spawn faces on the colony's ground");
        self.anchor = Some(s.center_m);
        self.placed = true;
        if let Some(store) = &self.spec.store {
            let at = self.at_offset(sim, store.offset_m);
            colony::place_store(sim.fauna_mut(), at, c.voxel_m, store.capacity_items).expect("colony manager store");
        }
        eprintln!("colony_manager: spawned {} colonists at minute {}", placed.len(), s.at_min);
    }

    fn at_offset(&self, sim: &Sim, offset: [f64; 2]) -> [f64; 3] {
        let a = self.anchor.expect("colony manager anchor");
        let c = sim.world().config();
        let x = ((a[0] + offset[0]) / c.voxel_m).floor() as i64;
        let z = ((a[1] + offset[1]) / c.voxel_m).floor();
        assert!(z >= 0.0 && z < f64::from(c.depth), "colony offset outside depth");
        position(sim, top(sim, x, z as u32).expect("colony offset needs dry support"))
    }

    fn minute(&mut self, sim: &mut Sim, minute: u64) {
        if !self.placed && minute >= self.spec.spawn.at_min {
            self.place(sim);
        }
        if !self.placed || self.anchor.is_none() {
            return;
        }
        for (i, grant) in self.spec.grants.iter().enumerate() {
            if !self.grants_done[i] && minute >= grant.at_min {
                let at = self.at_offset(sim, grant.offset_m);
                colony::place_item(sim.fauna_mut(), grant.stock.clone(), at).expect("colony manager grant");
                self.grants_done[i] = true;
            }
        }
        for (i, b) in self.spec.blueprints.iter().enumerate() {
            if self.blueprints_done[i] || minute < b.at_min {
                continue;
            }
            if b.cells.is_empty() {
                let bp = colony::blueprints::plan(sim.fauna().config(), b.kind, b.origin, &sim.world().view());
                colony::blueprints::place(sim.fauna_mut(), bp).expect("colony manager template");
                self.blueprints_done[i] = true;
                continue;
            }
            let cells = b
                .cells
                .iter()
                .map(|c| colony::SiteCell {
                    cell: c.cell,
                    material: c.material,
                    need: Some((c.key, c.qty)),
                    stock: None,
                    built: false,
                    wear: 0.0,
                    worn: false,
                })
                .collect();
            let id = colony::place_building(sim.fauna_mut(), b.kind, b.origin, cells, b.capacity_items).expect("colony manager blueprint");
            // CONTRACT's generic building op leaves the store's position unset.
            let v = sim.world().config().voxel_m;
            {
                let mut state = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
                let building = state.buildings.get(id).expect("placed");
                let at = building.at(v);
                if let Some(store) = building.store {
                    state.stores.get_mut(store).expect("placed").at = at;
                }
            }
            designate(sim, DesignationKind::Build { blueprint: id });
            self.blueprints_done[i] = true;
        }
        for (i, o) in self.spec.orders.iter().enumerate() {
            if self.orders_done[i] || minute < o.at_min { continue; }
            let state = sim.fauna().ecs().resource::<colony::ColonyState>();
            let b = state.buildings.0.iter().find(|b| b.origin == o.origin && b.kind == o.kind)
                .expect("station order needs its blueprint at its origin");
            let id = b.id;
            colony::jobs::craft::order(sim.fauna_mut(), id, o.count).expect("station order");
            self.orders_done[i] = true;
        }
        match self.spec.rule.kind {
            RuleKind::Greedy => self.greedy(sim),
        }
    }

    fn greedy(&self, sim: &mut Sim) {
        let r = &self.spec.rule;
        let state = colony::state(sim.fauna());
        let active: Vec<_> = state.designations.list.iter().filter(|d| d.status != Status::Done).collect();
        let budget = r.max_orders_per_min.min(r.max_open_orders.saturating_sub(active.len()));
        if budget == 0 {
            return;
        }
        let units = sim.fauna().config().settlement.units;
        let needs = |item| {
            let held: f64 = state
                .stores
                .0
                .iter()
                .flat_map(|s| &s.lots)
                .filter(|h| h.stock.item() == item)
                .map(|h| h.stock.items(&units))
                .sum();
            held < r.targets.get(&item).copied().unwrap_or(0.0)
        };
        let stone_needed = needs(Item::Stone);
        let spoil_needed = needs(Item::Spoil);
        let c = sim.world().config();
        let ring = f64::from(c.width) * c.voxel_m;
        let anchor = self.anchor.expect("placed");
        let dist = |s: Site| {
            let at = position(sim, s);
            distance(anchor, [at[0], at[2]], ring)
        };
        let mut candidates = Vec::new();
        let mut sites = BTreeSet::new();
        let flora = sim.flora().view();
        if needs(Item::Fruit) {
            sites.extend(flora.stands.iter().filter(|s| s.fruit > 0.0).map(|s| s.site));
            sites.extend(flora.cover.faces().iter().filter(|f| f.fruit > 0.0).map(|f| Site {
                x: f.face.x,
                y: f.face.y,
                z: f.face.z,
            }));
        }
        if needs(Item::Wood) {
            sites.extend(flora.ground.iter().filter(|g| g.dead_wood > 0.0).map(|g| g.site));
        }
        for &site in &sites {
            let d = dist(site);
            if d <= r.radius_m
                && !active.iter().any(|a| match &a.kind {
                    DesignationKind::Gather { sites } => sites.contains(&site),
                    DesignationKind::Dig { cells } => cells.contains(&[site.x, site.y, site.z]),
                    _ => false,
                })
            {
                candidates.push((d, [site.x, site.y, site.z], DesignationKind::Gather { sites: vec![site] }));
            }
        }
        if stone_needed || spoil_needed {
            let world = sim.world().view();
            for z in 0..c.depth {
                for x in 0..c.width {
                    // Cull columns before asking for their support face.
                    if distance(anchor, [(f64::from(x) + 0.5) * c.voxel_m, (f64::from(z) + 0.5) * c.voxel_m], ring) > r.radius_m {
                        continue;
                    }
                    let Some(site) = top(sim, i64::from(x), z) else {
                        continue;
                    };
                    let material = world.material_at(i64::from(x), site.y, z);
                    if !((material == Material::Rock && stone_needed) || (material == Material::Soil && spoil_needed)) {
                        continue;
                    }
                    let cell = [x, site.y, z];
                    // Leave occupied support and building cells to the explicit dig tools.
                    if sites.contains(&site)
                        || sim.fauna().view().animals.iter().any(|a| a.site == site)
                        || state
                            .buildings
                            .0
                            .iter()
                            .any(|b| (b.origin[0] == x && b.origin[2] == z) || b.cells.iter().any(|c| c.cell == cell))
                        || active.iter().any(|a| match &a.kind {
                            DesignationKind::Dig { cells } => cells.contains(&cell),
                            DesignationKind::Gather { sites } => sites.contains(&site),
                            _ => false,
                        })
                    {
                        continue;
                    }
                    candidates.push((dist(site), cell, DesignationKind::Dig { cells: vec![cell] }));
                }
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.name().cmp(b.2.name())));
        for (_, _, kind) in candidates.into_iter().take(budget) {
            designate(sim, kind);
        }
    }
}

/// Reuses CONTRACT's minute/tick/finish hook, with either its quick or the scripted manager.
/// Census measurement remains enabled even when neither script is selected.
pub struct Driver {
    quick: Option<super::colony_quick::Quick>,
    manager: Option<Manager>,
    from_min: u64,
    idle_ticks: u64,
    done: BTreeMap<JobKind, u64>,
    previous: BTreeMap<u64, (Job, bool)>,
}

impl Driver {
    pub fn from_args(args: &[String], sim: &mut Sim, minute: u64, loaded: bool) -> Self {
        let manager = Manager::from_args(args, sim, minute, loaded);
        let mut this = Self {
            quick: super::colony_quick::Quick::from_args(args),
            manager,
            from_min: minute,
            idle_ticks: 0,
            done: BTreeMap::new(),
            previous: BTreeMap::new(),
        };
        this.minute(sim, minute);
        this
    }

    pub fn minute(&mut self, sim: &mut Sim, minute: u64) {
        if let Some(m) = &mut self.manager {
            m.minute(sim, minute);
        }
        if let Some(q) = &mut self.quick {
            q.minute(sim, minute);
        }
        self.sample(sim, false);
    }

    pub fn tick(&mut self, sim: &Sim) {
        if let Some(q) = &mut self.quick {
            q.tick(sim);
        }
        self.sample(sim, true);
    }

    fn sample(&mut self, sim: &Sim, elapsed: bool) {
        let state = sim.fauna().ecs().get_resource::<colony::ColonyState>();
        if elapsed {
            self.idle_ticks += self.previous.values().filter(|(job, _)| job.kind == JobKind::Idle).count() as u64;
        }
        let mut current = BTreeMap::new();
        for animal in sim.fauna().view().animals {
            let Some((_, job, _, _)) = colony::colonist(sim.fauna(), animal.id) else {
                continue;
            };
            if let Some((old, committed)) = self.previous.get(&animal.id) {
                let designated_done = old
                    .designation
                    .and_then(|id| state?.designations.get(id))
                    .is_some_and(|d| d.status == Status::Done);
                // An idle transition alone can be cancellation, loss or a rejected op.
                // A completion needs a terminal successful receipt, a finished designation,
                // or a body's sleep phase ending. Removed bodies never count as completed.
                if old.generation != job.generation
                    && old.kind != JobKind::Idle
                    && (designated_done || *committed || (old.kind == JobKind::Sleep && old.phase == Phase::Sleeping && old.blocked.is_none()))
                {
                    *self.done.entry(old.kind).or_default() += 1;
                }
            }
            let committed = job.op.and_then(|id| state?.receipts.0.get(&id)).is_some_and(|r| {
                let Outcome::Committed(a) = r.outcome else {
                    return false;
                };
                if job.kind == JobKind::Haul {
                    // A fallback SetDown also commits, but did not deliver to its destination.
                    return a.stock.is_some_and(|id| {
                        state.is_some_and(|s| {
                            s.stocks().any(|(owner, h)| {
                                h.id == id
                                    && matches!(
                                        owner,
                                        colony::Owner::StoreLot { .. } | colony::Owner::Supplied { .. } | colony::Owner::Embodied { .. }
                                    )
                            })
                        })
                    });
                }
                a.stock.is_some() || a.taken.organic > 0.0 || a.cells != 0 || a.m3 > 0.0
            });
            current.insert(animal.id, (job, committed));
        }
        self.previous = current;
    }

    pub fn finish(&mut self, sim: &Sim) {
        if let Some(q) = &mut self.quick {
            q.finish(sim);
        }
        if self.manager.is_some() {
            eprintln!(
                "colony_manager: census complete; tally_from_min={} idle_colonist_min={:.6}; staged run checks liveness and all ledgers",
                self.from_min,
                self.idle_ticks as f64 / (f64::from(TICK_HZ) * 60.0)
            );
        }
    }

    pub fn header() -> String {
        Self::columns(None, None).into_iter().map(|(name, _)| format!(",settlement_{name}")).collect()
    }

    pub fn row(&self, sim: &Sim) -> Vec<String> {
        Self::columns(Some(self), Some(sim)).into_iter().map(|(_, value)| value).collect()
    }

    // One schema builds both headers and values, keeping all array dimensions aligned.
    fn columns(driver: Option<&Self>, sim: Option<&Sim>) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut add = |name: String, value: String| out.push((name, value));
        let state = sim.map(|s| colony::state(s.fauna())).unwrap_or_default();
        let ledger = state.ledger;
        add("tally_from_min".into(), driver.map_or(0, |d| d.from_min).to_string());
        add("alive".into(), sim.map_or(0, |s| colony::colonists(s.fauna()).len()).to_string());
        for cause in Departure::ALL {
            let name = match cause {
                Departure::Killed { by: Founder::Chorister } => "killed_by_veilhound",
                _ => cause.name(),
            };
            add(
                if cause == Departure::Removed {
                    "removed".into()
                } else {
                    format!("deaths_{name}")
                },
                sim.map_or(0, |s| s.fauna().view().ledger.deaths_by_founder_cause[Founder::Colonist.index()][cause.index()])
                    .to_string(),
            );
        }
        for kind in JobKind::ALL.into_iter().filter(|k| *k != JobKind::Idle) {
            add(
                format!("jobs_done_{}", kind.name()),
                driver.and_then(|d| d.done.get(&kind)).copied().unwrap_or(0).to_string(),
            );
            add(format!("job_ready_{}", kind.name()), u8::from(kind.ready()).to_string());
        }
        add(
            "idle_colonist_min".into(),
            format!("{:.9}", driver.map_or(0, |d| d.idle_ticks) as f64 / (f64::from(TICK_HZ) * 60.0)),
        );
        for (name, status) in [("open", Status::Open), ("done", Status::Done)] {
            add(
                format!("designations_{name}"),
                state.designations.list.iter().filter(|d| d.status == status).count().to_string(),
            );
        }
        add(
            "designations_claimed".into(),
            state
                .designations
                .list
                .iter()
                .filter(|d| matches!(d.status, Status::Claimed(_)))
                .count()
                .to_string(),
        );
        add("pending_ops".into(), state.pending.queue.len().to_string());
        for reason in colony::Blocked::ALL {
            add(
                format!("blocked_{}", reason.name()),
                state.designations.list.iter().filter(|d| d.blocked == Some(reason)).count().to_string(),
            );
        }
        for item in Item::ALL {
            let held: f64 = sim.map_or(0.0, |s| {
                state
                    .stores
                    .0
                    .iter()
                    .flat_map(|store| &store.lots)
                    .filter(|h| h.stock.item() == item)
                    .map(|h| h.stock.items(&s.fauna().config().settlement.units))
                    .sum()
            });
            add(format!("store_{}_items", item.name()), format!("{held:.9e}"));
        }
        let held = sim.map(|s| colony::holdings(s.fauna(), s.flora().config())).unwrap_or_default();
        for (name, t) in [
            ("held", held.taken),
            ("granted_in", ledger.granted_in),
            ("landed_in", ledger.landed_in),
            ("from_flora", ledger.from_flora),
            ("to_flora", ledger.to_flora),
            ("eaten_out", ledger.eaten_out),
            ("burned_out", ledger.burned_out),
        ] {
            for (component, value) in [("organic", t.organic), ("mineral", t.mineral), ("energy", t.energy)] {
                add(format!("{name}_{component}"), format!("{value:.9e}"));
            }
        }
        for m in 0..colony::ledger::MATERIAL_SLOTS {
            for (name, value) in [
                ("held", held.cells[m]),
                ("granted_in", ledger.cells_granted_in[m] as i64),
                ("from_world", ledger.cells_from_world[m] as i64),
                ("to_world", ledger.cells_to_world[m] as i64),
                ("built", ledger.cells_built[m] as i64),
                ("unbuilt", ledger.cells_unbuilt[m] as i64),
                ("world_delta", ledger.world_delta[m]),
            ] {
                add(format!("cells_{name}_{m}"), value.to_string());
            }
        }
        for (name, value) in [
            ("held", held.m3),
            ("granted_in", ledger.water_granted_in_m3),
            ("from_world", ledger.water_from_world_m3),
            ("to_world", ledger.water_to_world_m3),
        ] {
            add(format!("water_{name}_m3"), format!("{value:.9e}"));
        }
        let r = sim.map(|s| Residuals::of(s.world(), s.flora(), s.fauna())).unwrap_or_default();
        for (name, values) in [
            ("res", r.colony),
            ("eq_from_flora", r.from_flora),
            ("eq_to_flora", r.to_flora),
            ("eq_eaten", r.eaten),
        ] {
            for (component, value) in ["organic", "mineral", "energy"].into_iter().zip(values) {
                add(format!("{name}_{component}"), format!("{value:.9e}"));
            }
        }
        add("res_water".into(), format!("{:.9e}", r.colony_water));
        add("res_cells".into(), format!("{:.9e}", r.colony_cells));
        out
    }
}

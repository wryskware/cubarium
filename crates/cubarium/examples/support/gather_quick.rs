//! **J-GATHER's quick** (`design/colony-p1-plan-2026-10-21.md` §3 wave 2): `voxel_census …
//! colonists=SPEC.toml colony_quick=gather` on the wide world. At the colonists' placement minute
//! (COLONIST-BODY's spawn, `support/colonists.rs`), with them standing:
//! - a **store** (dev-placed, `store_organic` organic units) at the first colonist;
//! - **gather designations** (`jobs::gather::designate`) on every site within [`RADIUS_M`] of a
//!   colonist whose stand holds fruit or whose ground holds dead wood (at most [`MAX_SITES`],
//!   nearest first), one designation per [`TILE_M`] square of them, as a player drags an area
//!   (FOOD-STAPLE: a trip's take sums over its designation's sites). No grants: everything the
//!   colony holds came off the plants. The colony's own scavenging (carcass pools near the
//!   store, `jobs::butcher`) runs as in any world.
//!
//! Every tick it sums the Commit's and the boundary's records; every minute it prints one
//! `gather_quick:` line (takes, feeds, what the store holds by kind, the colony's books, the
//! jobs and phases of the colonists, their needs, and the colony's and cross-layer residuals);
//! the run's end prints the verdicts: something gathered off the plants, something stored,
//! something eaten from the store, the residuals within 1e-9 and the cells exact.

use std::collections::BTreeMap;

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::Sim;
use cubarium_voxel_sim::colony;
use cubarium_voxel_sim::staged::Residuals;

/// How far from a colonist a site is designated, metres.
const RADIUS_M: f64 = 12.0;
/// Sites designated at most.
const MAX_SITES: usize = 400;
/// The side of the square one gather designation covers, metres.
const TILE_M: f64 = 4.0;

#[derive(Default)]
struct Totals {
    committed: u64,
    rejected: u64,
    assigned: u64,
    requested: u64,
}

pub struct Quick {
    started: bool,
    store: Option<u64>,
    designations: usize,
    totals: Totals,
}

impl Quick {
    /// `colony_quick=gather` among `args`; `None` without it.
    pub fn from_args(args: &[String]) -> Option<Quick> {
        args.iter().any(|a| a == "colony_quick=gather").then(|| {
            eprintln!("gather_quick: on (a store and gather designations at the colonists' placement)");
            Quick { started: false, store: None, designations: 0, totals: Totals::default() }
        })
    }

    fn start(&mut self, sim: &mut Sim, minute: u64) {
        let colonists: Vec<cubarium_voxel_fauna::Animal> = sim.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).copied().collect();
        let Some(first) = colonists.first() else { return };
        self.started = true;
        let c = sim.world().config().clone();
        let v = c.voxel_m;
        let ring = f64::from(c.width) * v;
        let store_items = sim.fauna().config().settlement.store_organic;
        let at = [first.pose.x, first.pose.y_m, first.pose.z];
        self.store = Some(colony::place_store(sim.fauna_mut(), at, v, store_items).expect("the quick's store"));
        // The sites worth gathering near any colonist, nearest first.
        let near = |s: cubarium_voxel_flora::Site| {
            let (x, z) = ((f64::from(s.x) + 0.5) * v, (f64::from(s.z) + 0.5) * v);
            colonists
                .iter()
                .map(|a| {
                    let dx = (x - a.pose.x).rem_euclid(ring);
                    let dx = dx.min(ring - dx);
                    dx.hypot(z - a.pose.z)
                })
                .fold(f64::INFINITY, f64::min)
        };
        let view = sim.flora().view();
        let mut sites: Vec<(f64, cubarium_voxel_flora::Site)> = view
            .stands
            .iter()
            .filter(|s| s.fruit > 0.0)
            .map(|s| s.site)
            .chain(view.ground.iter().filter(|g| g.dead_wood > 0.0).map(|g| g.site))
            .map(|s| (near(s), s))
            .filter(|(d, _)| *d <= RADIUS_M)
            .collect();
        sites.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        sites.dedup_by_key(|s| s.1);
        sites.truncate(MAX_SITES);
        let (fruit, wood) = (
            sites.iter().filter(|(_, s)| view.stand_at(*s).is_some_and(|st| st.fruit > 0.0)).count(),
            sites.iter().filter(|(_, s)| view.ground_at(*s).is_some_and(|g| g.dead_wood > 0.0)).count(),
        );
        let mut tiles: BTreeMap<(i64, i64), Vec<cubarium_voxel_flora::Site>> = BTreeMap::new();
        for (_, s) in sites {
            let key = (((f64::from(s.x) + 0.5) * v / TILE_M).floor() as i64, ((f64::from(s.z) + 0.5) * v / TILE_M).floor() as i64);
            tiles.entry(key).or_default().push(s);
        }
        for (_, group) in tiles {
            if colony::jobs::gather::designate(sim.fauna_mut(), group).is_ok() {
                self.designations += 1;
            }
        }
        eprintln!(
            "gather_quick: started at minute {minute}: {} colonists, store {:?}, {} gather designations ({fruit} with stand fruit, {wood} with dead wood) within {RADIUS_M} m",
            colonists.len(),
            self.store,
            self.designations,
        );
    }

    /// Every tick: the Commit's and the boundary's records summed.
    pub fn tick(&mut self, sim: &Sim) {
        if !self.started {
            return;
        }
        let c = colony::commit_pass(sim.fauna());
        let t = &mut self.totals;
        t.committed += u64::from(c.committed);
        t.rejected += u64::from(c.rejected);
        let p = colony::pass(sim.fauna());
        t.assigned += u64::from(p.assigned);
        t.requested += u64::from(p.requested);
    }

    fn line(&self, sim: &Sim) -> String {
        let state = colony::state(sim.fauna());
        let books = colony::ledger(sim.fauna());
        let lot = |food| self.store.and_then(|s| state.stores.get(s)).and_then(|s| s.lot(colony::LotKey::Bio(food))).map_or(0.0, |h| h.stock.qty());
        let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
        let worst = |a: [f64; 3]| a.iter().map(|x| x.abs()).fold(0.0, f64::max);
        let mut jobs: BTreeMap<String, u32> = BTreeMap::new();
        let (mut hunger, mut asleep, mut n) = (0.0, 0, 0);
        for (id, _) in colony::colonists(sim.fauna()) {
            if let Some((_, job, _, needs)) = colony::colonist(sim.fauna(), id) {
                *jobs.entry(format!("{}/{}", job.kind.name(), job.phase.name())).or_default() += 1;
                hunger += needs.hunger;
                asleep += u32::from(needs.rest > 0.5);
                n += 1;
            }
        }
        let jobs: Vec<String> = jobs.into_iter().map(|(k, c)| format!("{k}:{c}")).collect();
        let t = &self.totals;
        format!(
            "committed={} rejected={} assigned={} requested={} stored_fruit={:.4} stored_wood={:.4} stored_meat={:.4} butcher_designations={} loose={} from_flora={:.4} eaten={:.4} \
             colonists={n} mean_hunger={:.3} asleep={asleep} jobs={} colony_res={:.2e} from_flora_res={:.2e} eaten_res={:.2e} cells_off={}",
            t.committed,
            t.rejected,
            t.assigned,
            t.requested,
            lot(colony::BioFood::Fruit),
            lot(colony::BioFood::Wood),
            lot(colony::BioFood::Meat),
            state.designations.list.iter().filter(|d| matches!(d.kind, colony::DesignationKind::Butcher { .. })).count(),
            state.items.0.len(),
            books.from_flora.organic,
            books.eaten_out.organic,
            if n > 0 { hunger / f64::from(n) } else { 0.0 },
            jobs.join(","),
            worst(r.colony),
            worst(r.from_flora),
            worst(r.eaten),
            r.colony_cells,
        )
    }

    /// The minute's hook (after the colonists' placement): start once they stand, then a line.
    pub fn minute(&mut self, sim: &mut Sim, minute: u64) {
        if !self.started {
            self.start(sim, minute);
        }
        if self.started {
            eprintln!("gather_quick: minute={minute} {}", self.line(sim));
            let state = colony::state(sim.fauna());
            let mut blocked = BTreeMap::<String, usize>::new();
            let mut reasons = BTreeMap::<String, u64>::new();
            for d in state.designations.list.iter().filter(|d| d.status == colony::Status::Open) {
                *blocked.entry(format!("{:?}", d.blocked)).or_default() += 1;
                for (why, count) in colony::Blocked::ALL.iter().zip(d.reasons) {
                    if count > 0 { *reasons.entry(why.name().to_string()).or_default() += u64::from(count); }
                }
            }
            eprintln!("gather_quick: assignment pass={:?} routes={:?} open_blocked={blocked:?} reasons={reasons:?}",
                colony::pass(sim.fauna()), colony::route_counters(sim.fauna()));
            let flora = sim.flora().view();
            let knobs = sim.fauna().config().settlement;
            eprintln!("gather_quick: source stocks stand_fruit_max={} dead_wood_max={} carrion_max={} carrion_sum={} trip_margin={} carry_body_fraction={}",
                flora.stands.iter().map(|s| s.fruit).fold(0.0, f64::max),
                flora.ground.iter().map(|g| g.dead_wood).fold(0.0, f64::max),
                flora.ground.iter().map(|g| g.carrion).fold(0.0, f64::max),
                flora.ground.iter().map(|g| g.carrion).sum::<f64>(),
                knobs.trip_margin, knobs.gather.carry_body_fraction);
            let cache = sim.fauna().ecs().resource::<colony::RouteCache>();
            for (id, _) in colony::colonists(sim.fauna()) {
                let Some((_, job, _, needs)) = colony::colonist(sim.fauna(), id) else { continue };
                if job.kind != colony::JobKind::Idle { continue; }
                let Some(a) = sim.fauna().view().animal(id).copied() else { continue };
                let epoch = a.founder.and_then(|f| cache.epoch(f));
                let node = epoch.and_then(|e| colony::route::node_of(&e.graph, &sim.world().view(), sim.fauna().config(), &a));
                eprintln!("gather_quick: idle={id} state={:?} eating={} fear={} route_ready={} node={node:?}",
                    a.state, a.eating, needs.fear, epoch.is_some());
            }
        }
    }

    /// The run's end: the summary and the verdicts.
    pub fn finish(&mut self, sim: &Sim) {
        if !self.started {
            eprintln!("gather_quick: FAIL never started (no colonist stood)");
            return;
        }
        let state = colony::state(sim.fauna());
        let books = colony::ledger(sim.fauna());
        let stored = self.store.and_then(|s| state.stores.get(s)).map_or(0.0, |s| s.lots.iter().map(|h| h.stock.qty()).sum::<f64>());
        let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
        let verdicts = [
            ("something gathered off the plants", books.from_flora.organic > 0.0),
            ("something stored", stored > 0.0 || books.eaten_out.organic > 0.0),
            ("something eaten from the store", books.eaten_out.organic > 0.0),
            ("nothing granted", books.granted_in.organic == 0.0),
            ("residuals within 1e-9, cells exact", r.out_of(1e-9).is_none()),
        ];
        eprintln!("gather_quick: end {}", self.line(sim));
        if let Some(why) = r.out_of(1e-9) {
            eprintln!("gather_quick: residuals: {why}");
        }
        for (what, ok) in verdicts {
            eprintln!("gather_quick: {} {what}", if ok { "PASS" } else { "FAIL" });
        }
    }
}

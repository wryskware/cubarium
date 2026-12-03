//! **J-WOOD-MEAT's quick** (`design/colony-p1-plan-2026-10-21.md` §3 wave 2): `voxel_census …
//! colonists=SPEC.toml colony_quick=wood_meat` on the wide world. At the colonists' placement
//! minute (COLONIST-BODY's spawn, `support/colonists.rs`), with them standing:
//! - a **store** (dev-placed, [`STORE_ITEMS`] organic units, room for a grazer's meat) at the first
//!   colonist;
//! - a **hunt designation** on the grown frondgrazer nearest the first colonist
//!   (`jobs::hunt::designate`); at the kill the hunt hands on to a butcher designation;
//! - a **fell designation** on the woody stand nearest the first colonist within [`RADIUS_M`]
//!   (`jobs::fell::designate`); its wood is hauled to the store.
//!
//! No grants: everything the colony holds came off the plants. Every minute it prints one
//! `wood_meat_quick:` line (the hunt's state and the prey, the colonists' strikes, hits and
//! dodges from the animal layer's books, the kills by colonists, the butcher designations, the
//! carcass's pool, the fell's state, what the store holds, the loose items, the jobs, the
//! colony's and cross-layer residuals); the run's end prints the verdicts: the grazer killed by
//! a colonist, meat stored, wood stored, the residuals within 1e-9 and the cells exact.

use std::collections::BTreeMap;

use cubarium_voxel_fauna::{Departure, Founder};
use cubarium_voxel_sim::Sim;
use cubarium_voxel_sim::colony;
use cubarium_voxel_sim::staged::Residuals;

/// The quick's store capacity, organic units (FOOD-STAPLE; a grown grazer's carrion is several hundred meat
/// units).
const STORE_ITEMS: f64 = 2000.0;
/// How far from the first colonist the fell's stand is looked for, metres.
const RADIUS_M: f64 = 12.0;

pub struct Quick {
    started: bool,
    store: Option<u64>,
    hunt: Option<(u64, u64)>,
    fell: Option<(u64, u64)>,
    carcass: Option<u64>,
}

impl Quick {
    /// `colony_quick=wood_meat` among `args`; `None` without it.
    pub fn from_args(args: &[String]) -> Option<Quick> {
        args.iter().any(|a| a == "colony_quick=wood_meat").then(|| {
            eprintln!("wood_meat_quick: on (a store, a hunt and a fell designation at the colonists' placement)");
            Quick { started: false, store: None, hunt: None, fell: None, carcass: None }
        })
    }

    fn start(&mut self, sim: &mut Sim, minute: u64) {
        let colonists: Vec<cubarium_voxel_fauna::Animal> = sim.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).copied().collect();
        if colonists.is_empty() {
            return;
        }
        self.started = true;
        let c = sim.world().config().clone();
        let v = c.voxel_m;
        // COLONY-STALLS: the colonists stand scattered round the lake, some on pockets of the
        // walking graph (seed 1: the first on 758 nodes, 3.2 m above the 667-node shelf where the
        // hunt's grazer fell), so the store, the prey and the stand are all taken on the walking
        // component of the colonist that stands on the largest one: what the colony is given
        // to work, it can walk between.
        let walk = {
            let view = sim.world().view();
            let cfg = sim.fauna().config();
            cfg.walking_graph(&cubarium_voxel_fauna::passage_view(&view, Founder::Colonist.passes_doors()), cfg.founder(Founder::Colonist))
        };
        let comp_at = |site: cubarium_voxel_flora::Site, x: f64, z: f64| walk.node_near(site, (x, z), 2).map(|i| walk.components[i]);
        let sizes = walk.sizes();
        let first = colonists
            .iter()
            .copied()
            .max_by_key(|a| (comp_at(a.site, a.pose.x, a.pose.z).and_then(|k| sizes.get(&k).copied()).unwrap_or(0), std::cmp::Reverse(a.id)))
            .expect("one colonist");
        let home = comp_at(first.site, first.pose.x, first.pose.z);
        eprintln!(
            "wood_meat_quick: the colony's ground: colonist {} on a walking component of {} nodes (largest {})",
            first.id,
            home.and_then(|k| sizes.get(&k).copied()).unwrap_or(0),
            sizes.values().copied().max().unwrap_or(0)
        );
        let ring = f64::from(c.width) * v;
        let dist = |x: f64, z: f64| {
            let dx = (x - first.pose.x).rem_euclid(ring);
            dx.min(ring - dx).hypot(z - first.pose.z)
        };
        let at = [first.pose.x, first.pose.y_m, first.pose.z];
        self.store = Some(colony::place_store(sim.fauna_mut(), at, v, STORE_ITEMS).expect("the quick's store"));
        // The grown grazer nearest the first colonist.
        let config = sim.fauna().config().clone();
        let birth = config.founder(Founder::Browser).core.birth_body;
        let grazer = sim
            .fauna()
            .view()
            .animals
            .iter()
            .filter(|a| a.founder == Some(Founder::Browser) && a.body >= birth && a.attached.is_none())
            .filter(|a| home.is_some() && comp_at(a.site, a.pose.x, a.pose.z) == home)
            .map(|a| (dist(a.pose.x, a.pose.z), a.id))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some((d, g)) = grazer
            && let Ok(id) = colony::jobs::hunt::designate(sim.fauna_mut(), g)
        {
            self.hunt = Some((id, g));
            let pa = sim.fauna().view().animals.iter().find(|a| a.id == g).copied().expect("listed");
            let (cp, gp) = (config.founder(Founder::Colonist), config.founder(Founder::Browser));
            let ratio = cp.size(first.body) / gp.size(pa.body);
            let per_hit = config.settlement.wood_meat.strike.power * ratio * (1.0 - gp.armour);
            eprintln!("wood_meat_quick: hunt designation {id} on grazer {g} at {d:.1} m (size ratio {ratio:.3}, wound per landed hit {per_hit:.3}, armour {})", gp.armour);
        }
        // The woody stand nearest the first colonist.
        let stand = sim
            .flora()
            .view()
            .stands
            .iter()
            .filter(|s| s.wood > 0.0)
            .filter(|s| home.is_some() && comp_at(s.site, (f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v) == home)
            .map(|s| (dist((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v), s.id, s.site, s.wood))
            .filter(|s| s.0 <= RADIUS_M)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some((d, s, site, wood)) = stand
            && let Ok(id) = colony::jobs::fell::designate(sim.fauna_mut(), s, site)
        {
            self.fell = Some((id, s));
            eprintln!("wood_meat_quick: fell designation {id} on stand {s} at {d:.1} m ({wood:.3} wood)");
        }
        eprintln!("wood_meat_quick: started at minute {minute}: {} colonists, store {:?}, hunt {:?}, fell {:?}", colonists.len(), self.store, self.hunt, self.fell);
    }

    fn line(&mut self, sim: &Sim) -> String {
        let state = colony::state(sim.fauna());
        let books = colony::ledger(sim.fauna());
        let view = sim.fauna().view();
        let l = view.ledger;
        let k = Founder::Colonist.index();
        let lot = |food| self.store.and_then(|s| state.stores.get(s)).and_then(|s| s.lot(colony::LotKey::Bio(food))).map_or(0.0, |h| h.stock.qty());
        let status = |d: Option<(u64, u64)>| d.and_then(|(id, _)| state.designations.get(id)).map_or("none".to_string(), |d| format!("{:?}", d.status));
        let prey = self.hunt.and_then(|(_, g)| view.animals.iter().find(|a| a.id == g).copied());
        let gap = prey.map(|p| {
            let ring = f64::from(sim.world().config().width) * sim.world().config().voxel_m;
            view.animals
                .iter()
                .filter(|a| a.founder == Some(Founder::Colonist))
                .map(|a| {
                    let dx = (a.pose.x - p.pose.x).rem_euclid(ring);
                    dx.min(ring - dx).hypot(a.pose.z - p.pose.z)
                })
                .fold(f64::INFINITY, f64::min)
        });
        let butchers: Vec<_> = state.designations.list.iter().filter(|d| matches!(d.kind, colony::DesignationKind::Butcher { .. })).collect();
        if let Some(colony::DesignationKind::Butcher { remains, .. }) = butchers.first().map(|d| d.kind.clone()) {
            self.carcass = Some(remains);
        }
        // REMAINS: what the butchered body still holds.
        let pool = self.carcass.and_then(|c| sim.fauna().view().remains.iter().find(|r| r.id == c)).map_or(0.0, |r| r.held.organic);
        let mut jobs: BTreeMap<&'static str, u32> = BTreeMap::new();
        for (id, _) in colony::colonists(sim.fauna()) {
            if let Some((_, job, _, _)) = colony::colonist(sim.fauna(), id) {
                *jobs.entry(job.kind.name()).or_default() += 1;
            }
        }
        let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
        let worst = |a: [f64; 3]| a.iter().map(|x| x.abs()).fold(0.0, f64::max);
        let mut haul_blocked = BTreeMap::<&str, usize>::new();
        for why in state.haul_blocked.values() {
            *haul_blocked.entry(why.name()).or_default() += 1;
        }
        format!(
            "hunt={} prey_alive={} prey_wound={:.3} prey_gap_m={} strikes={} hits={} dodges={} killed_by_colonist={} butcher_designations={} butcher_done={} carcass_pool={pool:.3} \
             fell={} store_meat={:.3} store_wood={:.3} loose={} loose_qty={:.3} from_flora={:.3} jobs={jobs:?} haul_blocked={haul_blocked:?} colony_res={:.2e} from_flora_res={:.2e} to_flora_res={:.2e} eaten_res={:.2e} cells_off={}",
            status(self.hunt),
            prey.is_some(),
            prey.map_or(0.0, |p| p.wound),
            gap.map_or("-".into(), |g| format!("{g:.2}")),
            l.strikes_by_founder[k],
            l.hits_by_founder[k],
            l.dodges_by_founder[k],
            l.deaths_by_cause[Departure::Killed { by: Founder::Colonist }.index()],
            butchers.len(),
            butchers.iter().filter(|d| d.status == colony::Status::Done).count(),
            status(self.fell),
            lot(colony::BioFood::Meat),
            lot(colony::BioFood::Wood),
            state.items.0.len(),
            state.items.0.iter().map(|i| i.stock.stock.qty()).sum::<f64>(),
            books.from_flora.organic,
            worst(r.colony),
            worst(r.from_flora),
            worst(r.to_flora),
            worst(r.eaten),
            r.colony_cells,
        )
    }

    /// Every tick: nothing (the books are cumulative).
    pub fn tick(&mut self, _sim: &Sim) {}

    /// The minute's hook (after the colonists' placement): start once they stand, then a line.
    pub fn minute(&mut self, sim: &mut Sim, minute: u64) {
        if !self.started {
            self.start(sim, minute);
        }
        if self.started {
            eprintln!("wood_meat_quick: minute={minute} {}", self.line(sim));
        }
    }

    /// The run's end: the summary and the verdicts.
    pub fn finish(&mut self, sim: &Sim) {
        if !self.started {
            eprintln!("wood_meat_quick: FAIL never started (no colonist stood)");
            return;
        }
        let line = self.line(sim);
        let state = colony::state(sim.fauna());
        let lot = |food| self.store.and_then(|s| state.stores.get(s)).and_then(|s| s.lot(colony::LotKey::Bio(food))).map_or(0.0, |h| h.stock.qty());
        let l = sim.fauna().view().ledger;
        let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
        let verdicts = [
            ("the hunted grazer killed by a colonist", self.hunt.is_some() && l.deaths_by_cause[Departure::Killed { by: Founder::Colonist }.index()] >= 1),
            ("meat stored", lot(colony::BioFood::Meat) > 0.0),
            ("wood stored", lot(colony::BioFood::Wood) > 0.0),
            ("residuals within 1e-9, cells exact", r.out_of(1e-9).is_none()),
        ];
        eprintln!("wood_meat_quick: end {line}");
        if let Some(why) = r.out_of(1e-9) {
            eprintln!("wood_meat_quick: residuals: {why}");
        }
        for (what, ok) in verdicts {
            eprintln!("wood_meat_quick: {} {what}", if ok { "PASS" } else { "FAIL" });
        }
    }
}

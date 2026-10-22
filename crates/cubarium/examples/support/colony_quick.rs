//! **Colony P1 CONTRACT's quick** (`design/colony-p1-plan-2026-10-21.md` §3.1, checks):
//! `voxel_census … colonists=SPEC.toml colony_quick=1` on the wide world. At the colonists'
//! placement minute (COLONIST-BODY's spawn, `support/colonists.rs`), with the colonists standing:
//! - a **store** (dev-placed, `store_organic` organic units) at the first colonist;
//! - **granted loose items** round each colonist (fruit, wood, a few cells of rock), booked
//!   `granted_in`: the assignment pass hands them out as hauls to the store;
//! - **generic cell ops** (`request_cell`, no job): a line of top-face digs across more edit
//!   chunks and cells than one flush takes (so the caps defer the rest), and a few fills from
//!   granted rock cells.
//!
//! Every tick it sums the Commit's record; every minute it prints one `colony_quick:` line (the
//! commit and flush totals, the biggest flush, the boundary's record, what the store holds, the
//! loose items, the colony's and cross-layer residuals, the route counters); the run's end
//! prints the summary and the verdicts: every flush within `flush_max_cells` and
//! `flush_max_chunks`, every queued op settled or still queued, something hauled into the store,
//! the residuals within 1e-9 and the cells exact.

use cubarium_voxel::Material;
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::Sim;
use cubarium_voxel_sim::colony;
use cubarium_voxel_sim::staged::Residuals;

/// Columns in the dig line: more than four 32-column edit chunks, more cells than one flush.
const DIG_LINE: u32 = 160;
/// Fills from granted rock.
const FILLS: u32 = 8;

#[derive(Default)]
struct Totals {
    committed: u64,
    rejected: u64,
    flushes: u64,
    cells: u64,
    deferred: u64,
    max_cells: u32,
    max_chunks: u32,
    assigned: u64,
    taken: u64,
    requested: u64,
}

pub struct Quick {
    started: bool,
    store: Option<u64>,
    ops: Vec<u64>,
    granted: usize,
    totals: Totals,
}

impl Quick {
    /// `colony_quick=1` among `args`; `None` without it.
    pub fn from_args(args: &[String]) -> Option<Quick> {
        args.iter().any(|a| a == "colony_quick=1").then(|| {
            eprintln!("colony_quick: on (store, grants and cell ops at the colonists' placement)");
            Quick { started: false, store: None, ops: Vec::new(), granted: 0, totals: Totals::default() }
        })
    }

    /// The top support face of column `(x, z)` with no standing water over it.
    fn top(sim: &Sim, x: i64, z: u32) -> Option<cubarium_voxel_flora::Site> {
        let world = sim.world();
        let c = world.config();
        let view = world.view();
        let s = cubarium_voxel_flora::highest_support(&view, x, z)?;
        if s.y + 1 >= c.height || view.free[c.index(i64::from(s.x), s.y + 1, s.z)] > 1e-6 {
            return None;
        }
        Some(s)
    }

    fn start(&mut self, sim: &mut Sim, minute: u64) {
        let colonists: Vec<cubarium_voxel_fauna::Animal> = sim.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).copied().collect();
        let Some(first) = colonists.first() else { return };
        self.started = true;
        let c = sim.world().config().clone();
        let v = c.voxel_m;
        let w = i64::from(c.width);
        let store_items = sim.fauna().config().settlement.store_organic;
        let at = [first.pose.x, first.pose.y_m, first.pose.z];
        self.store = Some(colony::place_store(sim.fauna_mut(), at, v, store_items).expect("the quick's store"));
        let bio = |food, organic| colony::Stock::bio(food, cubarium_voxel_flora::Taken { organic, mineral: 0.0, energy: 0.0 });
        // Grants round each colonist: a metre east, north and west.
        for a in &colonists {
            let (cx, cz) = ((a.pose.x / v).floor() as i64, (a.pose.z / v).floor() as i64);
            let k = (1.0 / v).round() as i64;
            let stocks = [bio(colony::BioFood::Fruit, 0.5), bio(colony::BioFood::Wood, 2.0), colony::Stock::cells(Material::Rock, 3)];
            for ((dx, dz), stock) in [(k, 0), (0, k), (-k, 0)].into_iter().zip(stocks) {
                let (x, z) = ((cx + dx).rem_euclid(w), (cz + dz).clamp(0, i64::from(c.depth) - 1) as u32);
                let Some(s) = Self::top(sim, x, z) else { continue };
                let at = [(f64::from(s.x) + 0.5) * v, f64::from(s.y + 1) * v, (f64::from(s.z) + 0.5) * v];
                if colony::place_item(sim.fauna_mut(), stock, at).is_ok() {
                    self.granted += 1;
                }
            }
        }
        // The dig line, six cells north of the store, centred on it; the fills six south.
        let (sx, sz) = ((at[0] / v).floor() as i64, (at[2] / v).floor() as i64);
        let (dig_z, fill_z) = ((sz + 6).clamp(0, i64::from(c.depth) - 1) as u32, (sz - 6).clamp(0, i64::from(c.depth) - 1) as u32);
        for i in 0..DIG_LINE {
            let x = (sx - i64::from(DIG_LINE / 2) + i64::from(i)).rem_euclid(w);
            let Some(s) = Self::top(sim, x, dig_z) else { continue };
            let m = sim.world().view().material_at(i64::from(s.x), s.y, s.z);
            if !m.is_solid() || m == Material::Bedrock {
                continue;
            }
            if let Ok(op) = colony::request_cell(sim.fauna_mut(), [s.x, s.y, s.z], m, Material::Air, None) {
                self.ops.push(op);
            }
        }
        for i in 0..FILLS {
            let x = (sx - i64::from(FILLS) + 2 * i64::from(i)).rem_euclid(w);
            let Some(s) = Self::top(sim, x, fill_z) else { continue };
            let cell = [s.x, s.y + 1, s.z];
            let at = [(f64::from(s.x) + 0.5) * v, f64::from(s.y + 1) * v, (f64::from(s.z) + 0.5) * v];
            let Ok(supply) = colony::place_item(sim.fauna_mut(), colony::Stock::cells(Material::Rock, 1), at) else { continue };
            self.granted += 1;
            if let Ok(op) = colony::request_cell(sim.fauna_mut(), cell, Material::Air, Material::Rock, Some(supply)) {
                self.ops.push(op);
            }
        }
        eprintln!(
            "colony_quick: started at minute {minute}: {} colonists, store {:?}, {} granted items, {} cell ops queued",
            colonists.len(),
            self.store,
            self.granted,
            self.ops.len()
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
        if c.flushed && c.cells > 0 {
            t.flushes += 1;
        }
        t.cells += u64::from(c.cells);
        t.deferred += u64::from(c.deferred);
        t.max_cells = t.max_cells.max(c.cells);
        t.max_chunks = t.max_chunks.max(c.chunks);
        let p = colony::pass(sim.fauna());
        t.assigned += u64::from(p.assigned);
        t.taken += u64::from(p.taken);
        t.requested += u64::from(p.requested);
    }

    fn line(&self, sim: &Sim) -> String {
        let state = colony::state(sim.fauna());
        let units = sim.fauna().config().settlement.units;
        let stored: f64 = self.store.and_then(|s| state.stores.get(s)).map_or(0.0, |s| s.held_items(&units));
        let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
        let rc = colony::route_counters(sim.fauna());
        let marks = sim.colony_marks();
        let t = &self.totals;
        let worst = |a: [f64; 3]| a.iter().map(|x| x.abs()).fold(0.0, f64::max);
        format!(
            "committed={} rejected={} flushes={} cells={} deferred={} max_cells={} max_chunks={} backlog={} assigned={} picked_up={} requested={} \
             stored_items={stored:.3} loose={} colony_res={:.2e} from_flora={:.2e} to_flora={:.2e} eaten={:.2e} cells_off={} \
             graph_nodes={} graph_edges={} graph_bytes={} fields={} field_bytes={} field_builds={} evictions={} invalidations={} approaches={} \
             marks_version={} marks_items={} marks_pending={} marks_stores={}",
            t.committed,
            t.rejected,
            t.flushes,
            t.cells,
            t.deferred,
            t.max_cells,
            t.max_chunks,
            state.pending.queue.len(),
            t.assigned,
            t.taken,
            t.requested,
            state.items.0.len(),
            worst(r.colony),
            worst(r.from_flora),
            worst(r.to_flora),
            worst(r.eaten),
            r.colony_cells,
            rc.nodes,
            rc.edges,
            rc.graph_bytes,
            rc.fields,
            rc.field_bytes,
            rc.field_builds,
            rc.evictions,
            rc.invalidations,
            rc.approaches,
            marks.version,
            marks.items.len(),
            marks.pending.len(),
            marks.stores.len(),
        )
    }

    /// The minute's hook (after the colonists' placement): start once they stand, then a line.
    pub fn minute(&mut self, sim: &mut Sim, minute: u64) {
        if !self.started {
            self.start(sim, minute);
        }
        if self.started {
            eprintln!("colony_quick: minute={minute} {}", self.line(sim));
        }
    }

    /// The run's end: the summary and the verdicts.
    pub fn finish(&mut self, sim: &Sim) {
        if !self.started {
            eprintln!("colony_quick: FAIL never started (no colonist stood)");
            return;
        }
        let knobs = sim.fauna().config().settlement;
        let state = colony::state(sim.fauna());
        let units = sim.fauna().config().settlement.units;
        let stored: f64 = self.store.and_then(|s| state.stores.get(s)).map_or(0.0, |s| s.held_items(&units));
        let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
        let settled = self.ops.iter().filter(|op| state.receipts.0.contains_key(op)).count();
        let pending = self.ops.iter().filter(|op| state.ops.0.contains_key(op)).count();
        let t = &self.totals;
        let verdicts = [
            ("flush within flush_max_cells", t.max_cells <= knobs.flush_max_cells),
            ("flush within flush_max_chunks", t.max_chunks <= knobs.flush_max_chunks),
            ("every cell op settled or queued", settled + pending == self.ops.len()),
            ("some cell op committed", t.cells > 0),
            ("something hauled into the store", stored > 0.0),
            ("residuals within 1e-9, cells exact", r.out_of(1e-9).is_none()),
        ];
        eprintln!("colony_quick: end {}", self.line(sim));
        eprintln!("colony_quick: ops {} queued at the start: {settled} settled, {pending} still queued", self.ops.len());
        if let Some(why) = r.out_of(1e-9) {
            eprintln!("colony_quick: residuals: {why}");
        }
        for (what, ok) in verdicts {
            eprintln!("colony_quick: {} {what}", if ok { "PASS" } else { "FAIL" });
        }
    }
}

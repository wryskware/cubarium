//! A dense edit gets its own writable ranges and claim pages. Each submission
//! advances the same frozen record list. Draw, compose and picks keep the published
//! buffers until the last batch and its lighting have been recorded.
//!
//! FRAME-TAILS: **a revision is built in steps, and a frame does a bounded number of them**.
//! The steps are the fork (the back copy, cloned from the published front), the replay (the
//! revision's queued inputs written into the back, at most a replay cap of stand writes a
//! step), the batches (at most [`LifeFeed::set_revision_budget`] stands planned a batch) and
//! the publish. A frame runs its first step whatever it is, and a later one only when it
//! fits: with no frame budget, the fork, the replay up to its cap and one batch; with one
//! ([`LifeFeed::set_revision_frame_budget`]), steps sized to what is left of the frame's
//! milliseconds by what earlier steps measured. A publish is only ever a frame's first step
//! and the frame's last: the new front's first frame settles its fades and emitter lists,
//! and the next revision forks on a later frame. While a revision builds, the front draws
//! the last one published, and every input waits in the front's queue for the next.
//!
//! PRESENT-PACE: **a split revision's steps run off the presenter**
//! ([`LifeFeed::set_revision_split`]): the frame that forks it hands it over once its own
//! commands are submitted ([`LifeFeed::take_revision`]; they hold the fork's copies), another
//! thread runs each later frame's replay and batch steps into its own encoder and submits
//! them ([`RevisionWork::step_frame`]), and hands it back planned; the presenter publishes it
//! as a frame's first step, as before ([`LifeFeed::bring_back`]). Away, it counts as staging:
//! the front plans nothing and every input queues for the next revision. Revisions fork,
//! write their inputs and publish in today's order; only the thread their steps run on (and
//! so the submission their commands go in, all before the publish's) changes.
use super::*;
use std::collections::VecDeque;

#[derive(Clone)]
pub(super) enum Input {
    Shapes(ShapeLib),
    Bend(f32),
    Timing(LifeTiming),
    Put(Vec<GpuInstance>),
    Remove(Vec<u32>),
    Leave(Vec<u32>, f32),
    Expire(f32),
    Rows(Vec<(u32, VoxelStyle)>),
}

/// FRAME-TAILS: an expiry's scan of the changing slots counts as one stand write per this
/// many slots scanned (a scan entry costs a small fraction of a write's `set_slot`).
const SCAN_PER_WRITE: usize = 256;
/// FRAME-TAILS: a replay step writes at most this many stands, or four batches' worth.
pub(super) const REPLAY_CAP: usize = 2048;
/// FRAME-TAILS: under a frame budget, a later step smaller than this waits for the next frame.
const MIN_STEP: usize = 64;

/// FRAME-TAILS: what the steps measured, milliseconds a unit, smoothed: what a later step of
/// a frame with a budget is sized by.
#[derive(Clone, Copy, Debug)]
pub(super) struct Costs {
    write_ms: f64,
    slot_ms: f64,
}

impl Default for Costs {
    fn default() -> Costs {
        Costs { write_ms: 0.004, slot_ms: 0.012 }
    }
}

fn smooth(old: f64, new: f64) -> f64 {
    if new.is_finite() { 0.75 * old + 0.25 * new } else { old }
}

#[derive(Clone)]
pub(super) struct Stage {
    pub(super) back: LifeFeed,
    /// The revision's inputs not yet written into the back, oldest first; the first of them
    /// already written up to `at` (a list split over steps).
    pub(super) queue: VecDeque<Input>,
    pub(super) at: usize,
    /// The expiry being written: its due slots, and how many are written.
    expiring: Option<(Vec<u32>, usize)>,
    /// Once every input is written: each slot the revision writes with its published record,
    /// by slot. The batches plan them in this order.
    pub(super) olds: Option<Vec<(u32, GpuInstance)>>,
    pub(super) next: usize,
    pages: BTreeSet<u32>,
    claims: BTreeSet<u32>,
    columns: BTreeSet<u32>,
    geometry: u32,
    appearance: u32,
}

impl Stage {
    pub(super) fn planned(&self) -> bool {
        self.olds.as_ref().is_some_and(|o| self.next >= o.len())
    }
}

pub(super) fn private_buffer(gpu: &Gpu, enc: &mut wgpu::CommandEncoder, buf: &mut wgpu::Buffer, label: &str) {
    let copy = super::super::upload::buffer(gpu, label, buf.size(), buf.usage());
    enc.copy_buffer_to_buffer(buf, 0, &copy, 0, buf.size());
    *buf = copy;
}

impl Input {
    /// The stand writes this input makes at most (an expiry: those due at its clock now).
    fn writes(&self, f: &LifeFeed) -> usize {
        match self {
            Input::Put(v) => v.len(),
            Input::Remove(v) | Input::Leave(v, _) => v.len(),
            Input::Shapes(lib) => f.arriving(lib),
            Input::Expire(now) => f.expire_due(*now).len(),
            Input::Bend(_) | Input::Timing(_) | Input::Rows(_) => 0,
        }
    }
}

impl LifeFeed {
    pub fn staging_revision(&self) -> bool { self.stage.is_some() || self.revision_away }

    pub fn revisions_owed(&self) -> bool { self.staging_revision() || !self.queued.is_empty() }

    /// Maximum changed stands in one dense batch, and in a front's writes planned at once.
    /// Installation can publish whole.
    pub fn set_revision_budget(&mut self, slots: usize) {
        self.revision_budget = slots.max(1);
    }

    /// FRAME-TAILS: **the presenter's milliseconds a frame for a revision's steps**: a frame's
    /// first step runs whatever it is; a later one runs only when what earlier steps measured
    /// says it fits in what is left (a batch or a replay step then smaller, down to
    /// [`MIN_STEP`]). `None` (the default): counts alone, one batch a frame.
    pub fn set_revision_frame_budget(&mut self, ms: Option<f64>) {
        self.frame_budget = ms.filter(|m| m.is_finite() && *m >= 0.0);
    }

    /// FRAME-TAILS: whether an input of `n` stand writes waits in the queue instead of landing
    /// in the front at once: a revision is staging or waiting, or the front's writes not yet
    /// planned would come to more than one batch (a first install and a whole rebuild, which
    /// publish whole, take everything at once).
    pub(super) fn must_queue(&self, n: usize) -> bool {
        self.staging_revision() || !self.queued.is_empty()
            || (n > 0 && self.published_slots > 0 && !self.stale && self.before.len() + n > self.revision_budget)
    }

    /// One input, written now (the front with nothing queued, or a staging back copy).
    fn write_input(&mut self, gpu: &Gpu, op: Input) -> Result<()> {
        match op {
            Input::Shapes(lib) => self.shapes_now(gpu, &lib)?,
            Input::Bend(bend) => self.bend_now(bend),
            Input::Timing(timing) => self.timing_now(timing),
            Input::Put(records) => self.put_now(&records),
            Input::Remove(slots) => self.remove_now(&slots),
            Input::Leave(slots, clock) => self.leave_now(&slots, clock),
            Input::Expire(clock) => {
                let due = self.expire_due(clock);
                self.expire_slots(&due);
            }
            Input::Rows(rows) => self.rows_now(&rows),
        }
        Ok(())
    }

    fn replay(&mut self, gpu: &Gpu) -> Result<()> {
        for op in std::mem::take(&mut self.queued) {
            self.write_input(gpu, op)?;
        }
        Ok(())
    }

    /// FRAME-TAILS: the queued inputs' stand writes at most (an expiry's due slots counted at
    /// the latest queued clock, which holds every earlier one's, plus every write before it),
    /// or `None` when one changes the timing or the bend (a whole rebuild, taken at once).
    fn queued_writes(&self) -> Option<usize> {
        let mut n = 0;
        let mut latest = None;
        for op in &self.queued {
            match op {
                Input::Bend(b) if *b != self.bend => return None,
                Input::Timing(t) if *t != self.timing => return None,
                Input::Expire(now) => latest = Some(latest.map_or(*now, |l: f32| l.max(*now))),
                op => n += op.writes(self),
            }
        }
        Some(n + latest.map_or(0, |now| self.expire_due(now).len()))
    }

    /// **The fork**: the back copy, with the front's writes not yet planned and the queue's
    /// inputs to write; the front shows its published records again.
    fn fork(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder) -> Stage {
        let meter = plant_meter::Sample::begin(gpu, enc, "fork");
        let queue: VecDeque<Input> = std::mem::take(&mut self.queued).into();
        // APP-STALL: the row users go to the back copy, not copied: only an expansion and a
        // colour change read them, and while this revision stages, both act on the back
        // (`record_expand` expands it; `colour_rows`, like every input, queues for it). The
        // rest of the CPU state is shared entry by entry (`PlantRanges`, the canopy layers).
        let mut rows = ranges::PlantRanges::default();
        self.ranges.hand_rows_to(&mut rows);
        // Most buffers are read-only here or frame-local. Duplicate just the state
        // written by expansion, captures, claims and the back revision's plant bytes.
        let _p = plant_meter::part("freeze_clone");
        let mut back = self.clone();
        back.shadow_changes = Default::default();
        back.far_changes = Default::default();
        drop(_p);
        let _p = plant_meter::part("freeze_buffers");
        rows.hand_rows_to(&mut back.ranges);
        for (buf, label) in [
            (&mut back.instances, "plant staging slots"),
            (&mut back.offsets, "plant staging directory"),
            (&mut back.cells, "plant staging cells"),
            (&mut back.cell_keys, "plant staging row keys"),
            (&mut back.prev_keys, "plant staging previous keys"),
            (&mut back.cell_edges, "plant staging edges"),
            (&mut back.original, "plant staging original motion"),
            (&mut back.bin_cells, "plant staging claimants"),
            (&mut back.bins, "plant staging bins"),
            (&mut back.colours.rows_buf, "plant staging rows"),
            (&mut back.colours.row_of_buf, "plant staging row map"),
        ] {
            private_buffer(gpu, enc, buf, label);
        }
        back.params = uniform(gpu, "plant staging params", std::mem::size_of::<Params>() as u64);
        back.planes.fork_canopy(gpu, enc);
        back.fade_defer();
        back.groups = None;
        back.dirty_group = None;
        drop(_p);
        // The front's own writes since its last expansion (at most a batch) went with the
        // back; the front reverts them.
        let _p = plant_meter::part("freeze_revert");
        let reverted = self.before.len();
        for (slot, mut old) in std::mem::take(&mut self.before) {
            old.slot = slot;
            self.set_slot(old);
        }
        self.slots = self.published_slots;
        self.before.clear();
        drop(_p);
        if let Some(m) = meter { m.finish(gpu, enc, reverted); }
        self.dirty_bricks.clear();
        self.colours.rows_dirty = None;
        self.colours.row_of_dirty = None;
        Stage {
            back, queue, at: 0, expiring: None, olds: None, next: 0, pages: BTreeSet::new(),
            claims: BTreeSet::new(), columns: BTreeSet::new(), geometry: 0, appearance: 0,
        }
    }

}

impl Stage {
    /// **A replay step**: at most `cap` stand writes of the revision's inputs into the back, in
    /// their order (a list split where the cap falls, an expiry's due slots likewise). Once
    /// they are all in, the slots written and their published records, for the batches. The
    /// writes made.
    fn replay_step(&mut self, gpu: &Gpu, cap: usize) -> Result<usize> {
        let _p = plant_meter::part("replay");
        let stage = self;
        let back = &mut stage.back;
        let mut done = 0;
        while done < cap {
            if let Some((due, at)) = stage.expiring.as_mut() {
                let end = (*at + cap - done).min(due.len());
                back.expire_slots(&due[*at..end]);
                done += end - *at;
                *at = end;
                if end == due.len() {
                    stage.expiring = None;
                }
                continue;
            }
            let Some(op) = stage.queue.pop_front() else { break };
            let left = cap - done;
            let at = std::mem::take(&mut stage.at);
            let split = |len: usize| (at + left).min(len);
            match op {
                Input::Put(v) => {
                    let end = split(v.len());
                    back.put_now(&v[at..end]);
                    done += end - at;
                    if end < v.len() { stage.queue.push_front(Input::Put(v)); stage.at = end; }
                }
                Input::Remove(v) => {
                    let end = split(v.len());
                    back.remove_now(&v[at..end]);
                    done += end - at;
                    if end < v.len() { stage.queue.push_front(Input::Remove(v)); stage.at = end; }
                }
                Input::Leave(v, t0) => {
                    let end = split(v.len());
                    back.leave_now(&v[at..end], t0);
                    done += end - at;
                    if end < v.len() { stage.queue.push_front(Input::Leave(v, t0)); stage.at = end; }
                }
                Input::Expire(now) => {
                    let _e = plant_meter::part("expire");
                    done += back.changing.len() / SCAN_PER_WRITE + 1;
                    stage.expiring = Some((back.expire_due(now), 0));
                }
                op => {
                    done += op.writes(back) + 1;
                    back.write_input(gpu, op)?;
                }
            }
        }
        if stage.queue.is_empty() && stage.expiring.is_none() && stage.olds.is_none() {
            // Release the revision-sized map once its sorted slots take over.
            let mut olds: Vec<(u32, GpuInstance)> = std::mem::take(&mut back.before).into_iter().collect();
            olds.sort_unstable_by_key(|o| o.0);
            stage.olds = Some(olds);
        }
        Ok(done)
    }

    /// **A batch**: the next `n` slots of the revision planned in the back (expanded, its
    /// canopy, plant bytes and emitter lists brought along). The slots planned.
    fn batch_step(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, n: usize, clock: f32) -> Result<usize> {
        let _p = plant_meter::part("stage_frame");
        let stage = self;
        let olds = stage.olds.as_ref().expect("the inputs written");
        let start = stage.next;
        let end = start.saturating_add(n).min(olds.len());
        let back = &mut stage.back;
        {
            let _p = plant_meter::part("stage_batch");
            if start != end || back.needs_batch(None) {
                back.expand_batch(gpu, enc, None, &olds[start..end])?;
            } else {
                back.update = PlantUpdate::default();
                back.dirty_bricks.clear();
            }
        }
        let _q = plant_meter::part("stage_canopy_bytes");
        back.record_canopy(gpu, enc, clock, None)?;
        back.record_plant_bytes(gpu, enc)?;
        drop(_q);
        {
            // APP-STALL-2: the batch's slots into the back's emitter lists now (CPU only).
            // FRAME-TAILS: the batch's alone; a slot written but not yet planned is counted
            // by its own batch (the rest at the publish).
            let _p = plant_meter::part("stage_emit_settle");
            back.emit_settle_slots(olds[start..end].iter().map(|o| o.0));
        }
        let update = &back.update;
        stage.geometry += update.geometry_slots;
        stage.appearance += update.appearance_slots;
        stage.claims.extend(&update.claim_pages);
        stage.pages.extend(&update.dirty_pages);
        stage.columns.extend(&update.dirty_columns);
        stage.next = end;
        Ok(end - start)
    }

}

impl LifeFeed {
    /// **The publish**: the planned back becomes the front, with the inputs that queued
    /// meanwhile.
    fn publish_step(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, dirty: Option<&wgpu::Buffer>) -> Result<()> {
        let _p = plant_meter::part("publish");
        let stage = self.stage.as_mut().expect("a staging revision");
        // Light can affect receivers in a column beyond the stand's own height.
        let (bw, bh, _) = self.brick_grid;
        if dirty.is_some() {
            for &col in &stage.columns {
                stage.pages.extend((0..bh).map(|y| col % bw + bw * (y + bh * (col / bw))));
            }
        }
        let back = &mut stage.back;
        back.dirty_bricks.extend(&stage.pages);
        if let Some(dirty) = dirty {
            back.ensure(gpu, enc, 0);
            let mut staging = Staging::default();
            let listed = back.flush_bricks(gpu, Some(dirty), &mut staging);
            staging.put_at(bytemuck::bytes_of(&listed), &back.params, std::mem::offset_of!(Params, listed) as u64);
            staging.record(gpu, enc)?;
            if listed > 0 {
                plant_meter::count("#expand_passes", 1);
                let group = &back.dirty_group.as_ref().expect("dirty pages").2;
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("publish plant pages"), timestamp_writes: None,
                });
                pass.set_pipeline(&back.pipelines.dirty_or);
                pass.set_bind_group(0, group, &[]);
                let (x, y) = grid(listed, WG);
                pass.dispatch_workgroups(x, y, 1);
            }
        }
        back.dirty_bricks.clear();
        // Whatever no batch counted (none, as a rule).
        back.emit_settle();
        let mut stage = self.stage.take().expect("finished revision");
        let back = &mut stage.back;
        back.update = PlantUpdate {
            geometry_slots: stage.geometry,
            appearance_slots: stage.appearance,
            claim_pages: stage.claims.into_iter().collect(),
            dirty_pages: stage.pages.into_iter().collect(),
            dirty_columns: stage.columns.into_iter().collect(),
        };
        back.planes.publish(&mut self.planes);
        back.shadow_changes = self.shadow_changes.clone();
        back.far_changes = self.far_changes.clone();
        back.publish_shadow_changes();
        back.revision = self.revision + 1;
        back.last_frame = self.last_frame;
        back.queued = std::mem::take(&mut self.queued);
        back.costs = self.costs;
        back.frame_budget = self.frame_budget;
        back.revision_budget = self.revision_budget;
        let _p = plant_meter::part("publish_swap");
        let front = std::mem::replace(self, stage.back);
        drop_off_frame(gpu, front);
        Ok(())
    }

    pub fn record_expand(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder,
        dirty: Option<&wgpu::Buffer>) -> Result<LifeOut> {
        self.advance_expansion(gpu, enc, dirty)?;
        Ok(self.out())
    }

    /// Advance this frame without constructing another set of draw handles. A quiet frame
    /// only retires the previous update, so lighting never republishes stale dirty columns.
    pub fn advance_expansion(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder,
        dirty: Option<&wgpu::Buffer>) -> Result<()> {
        plant_meter::frame(&mut self.last_frame);
        // PRESENT-PACE: the canopy clock this frame's revision steps plan with (read before
        // this frame's canopy, as the steps run here always read it); a split revision's
        // steps for this frame take it with them ([`Self::revision_clock`]).
        self.tick_clock = self.planes.clock();
        self.advanced = false;
        self.advance_why = "";
        if self.revision_away {
            // The front plans nothing while a revision stages, here or away.
            self.update = PlantUpdate::default();
            return Ok(());
        }
        if !self.revisions_owed() && !self.needs_batch(dirty) {
            self.update = PlantUpdate::default();
            self.dirty_bricks.clear();
            return Ok(());
        }
        let began = std::time::Instant::now();
        let mut steps = 0;
        self.advanced = true;
        if self.stage.is_none() {
            // A first install, a whole rebuild and a small enough edit are planned at once.
            let direct = self.stale || self.published_slots == 0
                || self.queued_writes().is_none_or(|w| self.before.len() + w <= self.revision_budget);
            if direct {
                {
                    let _p = plant_meter::part("replay");
                    self.replay(gpu)?;
                }
                let _p = plant_meter::part("expand_direct");
                if !self.needs_batch(dirty) {
                    self.advance_why = "replay";
                    self.update = PlantUpdate::default();
                    self.dirty_bricks.clear();
                    return Ok(());
                }
                self.advance_why = "batch";
                let mut before: Vec<_> = self.before.drain().collect();
                before.sort_unstable_by_key(|b| b.0);
                return self.expand_batch(gpu, enc, dirty, &before);
            }
            let _p = plant_meter::part("freeze");
            self.stage = Some(Box::new(self.fork(gpu, enc)));
            plant_meter::count("#forks", 1);
            steps = 1;
            self.advance_why = "fork";
        }
        // The front plans nothing while a revision stages.
        self.update = PlantUpdate::default();
        if self.split && steps == 1 {
            // PRESENT-PACE: forked this frame: the rest of this frame's steps run away, once
            // this frame's commands (the fork's copies) are submitted.
            return Ok(());
        }
        let stage = self.stage.as_mut().expect("a staging revision");
        if stage.planned() {
            // Only ever a frame's first step, and its last.
            if steps == 0 {
                self.publish_step(gpu, enc, dirty)?;
                // The back copy is the front now (`publish_step`): its own reason and flag.
                self.advanced = true;
                self.advance_why = "publish";
                plant_meter::count("#publishes", 1);
            }
            return Ok(());
        }
        if steps == 0 {
            self.advance_why = "steps";
        }
        let clock = self.tick_clock;
        stage.run_steps(gpu, enc, clock, &mut self.costs, self.frame_budget, self.revision_budget, steps, began)
    }

    /// PRESENT-PACE: **run a revision's steps off the presenter** (`on`) or here (the
    /// default). A revision already staging here finishes here.
    pub fn set_revision_split(&mut self, on: bool) {
        self.split = on;
    }

    /// PRESENT-PACE: the revision forked this frame, to step on another thread: taken once
    /// this frame's commands are submitted (they hold its fork's copies). `None`: none was
    /// forked this frame (or the revision is not split). Until it comes back
    /// ([`Self::bring_back`]) it counts as staging.
    pub fn take_revision(&mut self) -> Option<RevisionWork> {
        if !self.split || self.revision_away || !self.stage.as_ref().is_some_and(|s| s.fresh()) {
            return None;
        }
        let stage = self.stage.take()?;
        self.revision_away = true;
        Some(RevisionWork { stage, costs: self.costs, revision_budget: self.revision_budget, steps: 1 })
    }

    /// PRESENT-PACE: a revision taken by [`Self::take_revision`] comes back (planned, or not
    /// after an error: then it steps here). The next frame publishes a planned one as its
    /// first step.
    pub fn bring_back(&mut self, work: RevisionWork) {
        self.stage = Some(work.stage);
        self.costs = work.costs;
        self.revision_away = false;
    }

    /// FEED-PACE: the last [`Self::advance_expansion`] had work (a batch, a fork, a
    /// revision's steps or its publish), not only the last update retired.
    pub fn advanced(&self) -> bool {
        self.advanced
    }

    /// FEED-STEP: **what the last [`Self::advance_expansion`] did** (the meter's reason code):
    /// `batch` (a direct expansion), `publish` (a revision published), `fork` (a revision
    /// forked, with its first steps here unless split), `steps` (a staging revision's steps
    /// here), `replay` (queued inputs written, nothing expanded); empty: nothing.
    pub fn advance_why(&self) -> &'static str {
        self.advance_why
    }

    /// FEED-STEP: **the last [`Self::advance_expansion`] may have changed what the front
    /// draws** (a direct batch, a revision's publish, or queued inputs written: a timing or
    /// bend input moves the colours with no batch), which the glow, the emitter table and the
    /// plant draw read. A fork or a staging revision's steps leave the front as it was.
    pub fn front_moved(&self) -> bool {
        matches!(self.advance_why, "batch" | "publish" | "replay")
    }

    /// FEED-STEP: **[`Self::advance_expansion`] would record nothing this frame**: a revision is
    /// away, or none is owed and no batch is. [`Self::advance_quiet`] is then that call.
    pub fn expansion_quiet(&self) -> bool {
        self.revision_away || (!self.revisions_owed() && !self.needs_batch(None))
    }

    /// FEED-STEP: this frame's [`Self::advance_expansion`] when [`Self::expansion_quiet`] holds,
    /// without an encoder: the same bookkeeping (the revision's clock, the last update retired)
    /// and no commands.
    pub fn advance_quiet(&mut self) {
        debug_assert!(self.expansion_quiet(), "advance_quiet with work owed");
        plant_meter::frame(&mut self.last_frame);
        self.tick_clock = self.planes.clock();
        self.advanced = false;
        self.advance_why = "";
        self.update = PlantUpdate::default();
        if !self.revision_away {
            self.dirty_bricks.clear();
        }
    }

    /// PRESENT-PACE: a revision is away, stepping on another thread.
    pub fn revision_away(&self) -> bool {
        self.revision_away
    }

    /// PRESENT-PACE: the canopy clock this frame's revision steps plan with (as of its
    /// [`Self::advance_expansion`]).
    pub fn revision_clock(&self) -> f32 {
        self.tick_clock
    }
}

/// PRESENT-PACE: **a revision away from the presenter** ([`LifeFeed::take_revision`]): its
/// back copy and inputs, what the steps measured, and its batch size. `Send`: it goes to
/// another thread whole and comes back whole.
pub struct RevisionWork {
    stage: Box<Stage>,
    costs: Costs,
    revision_budget: usize,
    /// Steps already taken in the frame being stepped (the fork's, for its own frame).
    steps: usize,
}

impl RevisionWork {
    /// **One presenter frame's steps** into `enc` (submit it after; before the revision is
    /// handed back): as the presenter would have run them that frame (its canopy `clock`,
    /// `budget_ms` a frame, the first step whatever it is unless the fork was it). Whether
    /// the revision is now planned (hand it back: the next frame publishes it).
    pub fn step_frame(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, clock: f32, budget_ms: Option<f64>) -> Result<bool> {
        let began = std::time::Instant::now();
        let steps = std::mem::take(&mut self.steps);
        if !self.stage.planned() {
            self.stage.run_steps(gpu, enc, clock, &mut self.costs, budget_ms, self.revision_budget, steps, began)?;
        }
        Ok(self.stage.planned())
    }

    /// Planned: every slot written and planned; only its publish is left.
    pub fn planned(&self) -> bool {
        self.stage.planned()
    }
}

impl Stage {
    /// Forked and not yet stepped: no input written, nothing planned.
    fn fresh(&self) -> bool {
        self.olds.is_none() && self.at == 0 && self.expiring.is_none() && self.next == 0
    }

    /// **A frame's steps** after `steps` taken already this frame (the fork counts one), the
    /// frame's milliseconds from `began`: replay steps until every input is written, then
    /// batches, each sized by `budget_ms` (or by counts alone without one), until the budget
    /// or the counts say stop or the revision is planned. Never its publish.
    #[allow(clippy::too_many_arguments)]
    fn run_steps(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, clock: f32, costs: &mut Costs,
        budget_ms: Option<f64>, revision_budget: usize, mut steps: usize, began: std::time::Instant) -> Result<()> {
        let ms = || began.elapsed().as_secs_f64() * 1e3;
        let replay_cap = REPLAY_CAP.max(revision_budget.saturating_mul(4));
        let (mut replayed, mut batches) = (0, 0);
        loop {
            let left = budget_ms.map(|b| b - ms());
            if self.planned() {
                break;
            }
            if self.olds.is_none() {
                // Counts alone: a replay cap a frame. With a frame budget: a replay cap a step,
                // as many steps as the budget holds.
                let mut cap = match budget_ms {
                    None => replay_cap.saturating_sub(replayed),
                    Some(_) => replay_cap,
                };
                if steps > 0 && let Some(left) = left {
                    cap = cap.min((left.max(0.0) / costs.write_ms) as usize);
                    if cap < MIN_STEP { break; }
                }
                if cap == 0 { break; }
                let t = ms();
                let n = self.replay_step(gpu, cap)?;
                if n >= MIN_STEP { costs.write_ms = smooth(costs.write_ms, (ms() - t) / n as f64); }
                replayed += n;
                steps += 1;
                continue;
            }
            let mut n = revision_budget;
            match left {
                None if batches > 0 => break,
                Some(left) if steps > 0 => {
                    n = n.min((left.max(0.0) / costs.slot_ms) as usize);
                    // A whole batch smaller than the least step still runs when it fits.
                    if n < MIN_STEP.min(revision_budget) { break; }
                }
                _ => {}
            }
            let t = ms();
            let planned = self.batch_step(gpu, enc, n, clock)?;
            if planned >= MIN_STEP { costs.slot_ms = smooth(costs.slot_ms, (ms() - t) / planned as f64); }
            plant_meter::count("#planned", planned);
            batches += 1;
            steps += 1;
        }
        plant_meter::count("#replayed", replayed);
        Ok(())
    }
}

/// APP-STALL-2: **a replaced front is freed on its own thread**, not on the presenter's frame
/// (5-8 ms on World 5: 150k stands' entries and records). It holds nothing the new front
/// reads: its CPU state is its own or shared behind `Arc`s (dropping it only lowers their
/// counts), and its GPU buffers are wgpu handles, which any thread may release. FREE-THREAD:
/// the thread is the device's (`off_frame.rs`), joined when the device goes, so no front is
/// still being freed when the process ends; a full or closed queue frees it here, as before.
fn drop_off_frame(gpu: &Gpu, front: LifeFeed) {
    gpu.free_off_frame(front);
}

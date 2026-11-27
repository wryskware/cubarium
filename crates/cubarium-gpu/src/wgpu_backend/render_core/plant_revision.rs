//! A dense edit gets its own writable ranges and claim pages. Each submission
//! advances the same frozen record list. Draw, compose and picks keep the published
//! buffers until the last batch and its lighting have been recorded.
use super::*;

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

#[derive(Clone)]
pub(super) struct Stage {
    pub(super) back: LifeFeed,
    records: Vec<GpuInstance>,
    next: usize,
    pages: BTreeSet<u32>,
    claims: BTreeSet<u32>,
    columns: BTreeSet<u32>,
    geometry: u32,
    appearance: u32,
}

pub(super) fn private_buffer(gpu: &Gpu, enc: &mut wgpu::CommandEncoder, buf: &mut wgpu::Buffer, label: &str) {
    let copy = super::super::upload::buffer(gpu, label, buf.size(), buf.usage());
    enc.copy_buffer_to_buffer(buf, 0, &copy, 0, buf.size());
    *buf = copy;
}

impl LifeFeed {
    pub fn staging_revision(&self) -> bool { self.stage.is_some() }

    pub fn revisions_owed(&self) -> bool { self.stage.is_some() || !self.queued.is_empty() }

    /// Maximum changed stands in one dense batch. Installation can publish whole.
    pub fn set_revision_budget(&mut self, slots: usize) {
        self.revision_budget = slots.max(1);
    }

    fn replay(&mut self, gpu: &Gpu) -> Result<()> {
        for op in std::mem::take(&mut self.queued) {
            match op {
                Input::Shapes(lib) => self.set_shapes(gpu, &lib)?,
                Input::Bend(bend) => self.set_bend_exponent(bend),
                Input::Timing(timing) => self.set_timing(timing),
                Input::Put(records) => self.upsert(&records),
                Input::Remove(slots) => self.remove(&slots),
                Input::Leave(slots, clock) => self.leave(&slots, clock),
                Input::Expire(clock) => self.expire(clock),
                Input::Rows(rows) => self.colour_rows(&rows),
            }
        }
        Ok(())
    }

    fn freeze(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder) -> Stage {
        let meter = plant_meter::Sample::begin(gpu, enc, "fork");
        let mut records = Vec::with_capacity(self.before.len());
        for (slot, mut old) in std::mem::take(&mut self.before) {
            records.push(self.record(slot));
            old.slot = slot;
            self.set_slot(old);
        }
        self.slots = self.published_slots;
        self.pending.clear();
        self.before.clear();
        records.sort_unstable_by_key(|r| r.slot);

        // APP-STALL: the row users go to the back copy, not copied: only an expansion and a
        // colour change read them, and while this revision stages, both act on the back
        // (`record_expand` expands it; `colour_rows`, like every input, queues for it). The
        // rest of the CPU state is shared entry by entry (`PlantRanges`, the canopy layers).
        let mut rows = ranges::PlantRanges::default();
        self.ranges.hand_rows_to(&mut rows);
        // Most buffers are read-only here or frame-local. Duplicate just the state
        // written by expansion, captures, claims and the back revision's plant bytes.
        let mut back = self.clone();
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
        back.groups = None;
        back.dirty_group = None;
        if let Some(m) = meter { m.finish(gpu, enc, records.len()); }
        self.dirty_bricks.clear();
        self.colours.rows_dirty = None;
        self.colours.row_of_dirty = None;
        Stage {
            back, records, next: 0, pages: BTreeSet::new(), claims: BTreeSet::new(),
            columns: BTreeSet::new(), geometry: 0, appearance: 0,
        }
    }

    pub fn record_expand(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder,
        dirty: Option<&wgpu::Buffer>) -> Result<LifeOut> {
        plant_meter::frame(&mut self.last_frame);
        if self.stage.is_none() {
            self.replay(gpu)?;
            if self.stale || self.published_slots == 0 || self.before.len() <= self.revision_budget {
                return self.expand_batch(gpu, enc, dirty);
            }
            self.stage = Some(Box::new(self.freeze(gpu, enc)));
        }
        let stage = self.stage.as_mut().expect("frozen revision");
        let end = stage.next.saturating_add(self.revision_budget).min(stage.records.len());
        for &r in &stage.records[stage.next..end] {
            stage.back.set_slot(r);
            stage.back.pending.push(r);
        }
        let back = &mut stage.back;
        back.expand_batch(gpu, enc, None)?;
        let clock = self.planes.clock();
        back.record_canopy(gpu, enc, clock, None)?;
        back.record_plant_bytes(gpu, enc)?;
        let update = &back.update;
        stage.geometry += update.geometry_slots;
        stage.appearance += update.appearance_slots;
        stage.claims.extend(&update.claim_pages);
        stage.pages.extend(&update.dirty_pages);
        stage.columns.extend(&update.dirty_columns);
        stage.next = end;
        self.update = PlantUpdate::default();
        if end < stage.records.len() {
            return Ok(self.out());
        }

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
            back.ensure(gpu, enc);
            let mut staging = Staging::default();
            let listed = back.flush_bricks(gpu, Some(dirty), &mut staging);
            staging.put_at(bytemuck::bytes_of(&listed), &back.params, std::mem::offset_of!(Params, listed) as u64);
            staging.record(gpu, enc)?;
            if listed > 0 {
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
        back.revision = self.revision + 1;
        back.last_frame = self.last_frame;
        back.queued = std::mem::take(&mut self.queued);
        *self = stage.back;
        Ok(self.out())
    }
}

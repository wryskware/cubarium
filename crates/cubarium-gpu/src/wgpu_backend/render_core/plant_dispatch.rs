//! One frozen set of slot and brick jobs, published in queue order. Buffers named by
//! an earlier submission stay alive through wgpu's command buffer references.
use super::*;

#[derive(Debug, Default, Clone)]
pub struct PlantUpdate {
    pub geometry_slots: u32,
    pub appearance_slots: u32,
    pub claim_pages: Vec<u32>,
    pub dirty_pages: Vec<u32>,
    pub dirty_columns: Vec<u32>, // horizontal 8 × 8 brick columns
}

#[derive(Default)]
pub(super) struct Work {
    geometry: Vec<[u32;4]>,
    appearance: Vec<[u32;4]>,
    pages: Vec<[u32;4]>,
    members: Vec<[u32;4]>,
    finish: bool,
}

impl Work {
    pub(super) fn upload_bytes(&self) -> usize {
        16 * (self.geometry.len() + self.appearance.len() + self.pages.len() + self.members.len())
            + 4 * self.pages.len()
    }
}

impl LifeFeed {
    pub fn last_plant_update(&self) -> &PlantUpdate {
        &self.update
    }

    pub(super) fn plan_update(&mut self, before: HashMap<u32,GpuInstance>,
        captures: &[([u32;4],GpuInstance)]) -> Work {
        let mut work = Work::default();
        let mut pages = BTreeSet::new();
        let mut edges = BTreeSet::new();
        let fresh: BTreeSet<_> = captures.iter().map(|c| c.0[0]).collect();
        let from_changed: BTreeSet<_> = self.from_dirty.iter().map(|&(s,_)| s).collect();
        let mut slots: BTreeSet<_> = before.keys().copied().collect();
        if self.stale { slots.extend(0..self.slots); }
        for slot in slots {
            let mut r = self.record(slot);
            r.slot = slot;
            if !r.alive() && !before.contains_key(&slot) { continue; }
            let _d = plant_meter::part("plan_picks_moved");
            self.picks.set(slot,r.alive().then(|| r.stand_id()));
            let old = before.get(&slot).copied().unwrap_or(r);
            self.planes.record_moved(&old, &r, self.wrap_z);
            drop(_d);
            let _d = plant_meter::part("plan_geometry_test");
            let captured = self.captures.contains_key(&slot);
            let forced = self.force_geometry.remove(&slot);
            let geometry = forced || self.stale || ranges::geometry(&self.models, &old, &r, self.moving_captures.contains(&slot));
            drop(_d);
            if geometry {
                let bound = self.cells_of(&r) as u32 + self.orphans.get(&slot).copied().unwrap_or(0);
                let _p = plant_meter::part("plan_ranges");
                self.emit_touch(slot);
                self.ranges.update(&self.models, old, r, self.dims, self.wrap_z,
                    fresh.contains(&slot), captured, bound, &mut pages);
                drop(_p);
                let _p = plant_meter::part("plan_rows");
                self.ranges.refresh_rows(&self.models, &r, fresh.contains(&slot), captured);
                work.geometry.push([slot,self.ranges.range(slot).start,0,0]);
            } else if (old.look,old.accent,old.prev_accent,(old.bits >> SPECIES_SHIFT) & 255,settled(&old))
                != (r.look,r.accent,r.prev_accent,(r.bits >> SPECIES_SHIFT) & 255,settled(&r))
                || fresh.contains(&slot) || from_changed.contains(&slot) {
                let _p = plant_meter::part("plan_rows");
                self.ranges.refresh_rows(&self.models, &r, fresh.contains(&slot), captured);
                work.appearance.push([slot,self.ranges.range(slot).start,0,0]);
                self.ranges.touch(slot, &mut edges);
            }
            if old.site != r.site || (old.bits ^ r.bits) >> ORDER_SHIFT != 0 {
                self.ranges.touch(slot,&mut pages);
            }
        }
        if u64::from(self.ranges.cells.top) > MAX_DRAWN_CELLS && self.bound <= MAX_DRAWN_CELLS {
            self.ranges.compact();
            let cleared = work.geometry.iter().filter(|job| !self.record(job[0]).alive()).copied();
            let mut jobs: Vec<_> = cleared.collect();
            for r in self.records.iter().filter(|r| r.alive()) {
                jobs.push([r.slot, self.ranges.range(r.slot).start, 0, 0]);
                self.ranges.touch(r.slot, &mut pages);
            }
            work.geometry = jobs;
            work.appearance.clear();
        }
        let _p = plant_meter::part("plan_pages");
        self.ranges.reserve_pages(&pages);
        for &b in &pages {
            let base = self.ranges.pages.get(&b).map_or(0, |p| p.range.start);
            work.pages.push([b,base,0,0]);
            if let Some(page) = self.ranges.pages.get(&b) {
                for &slot in &page.stands {
                    work.members.push([b,slot,self.ranges.range(slot).start,0]);
                }
            }
        }
        drop(_p);
        let _p = plant_meter::part("plan_post");
        edges.extend(&pages);
        edges.extend(self.dirty_bricks.iter().copied());
        self.byte_pages.extend(edges.iter().copied());
        let (bw,bh,_) = self.brick_grid;
        self.update.dirty_columns = edges.iter().map(|&b| b % bw + bw * (b / (bw*bh)))
            .collect::<BTreeSet<_>>().into_iter().collect();
        // A changed crown count affects bytes of other resident heights in its column.
        for &column in &self.update.dirty_columns {
            for y in 0..bh {
                let b = column % bw + bw * (y + bh * (column / bw));
                if self.ranges.pages.contains_key(&b) { edges.insert(b); }
            }
        }
        self.dirty_bricks = edges.iter().copied().collect();
        self.update.dirty_pages = edges.into_iter().collect();
        self.update.geometry_slots = work.geometry.len() as u32;
        self.update.appearance_slots = work.appearance.len() as u32;
        self.update.claim_pages = pages.into_iter().collect();
        work.finish = !work.geometry.is_empty() || self.stale;
        work
    }

    pub(super) fn dispatch_update(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, work: Work) -> Result<()> {
        let p = &self.pipelines;
        let dispatch = |encoder: &mut wgpu::CommandEncoder, pipe: &wgpu::ComputePipeline,
            name, entries: &[(u32,&wgpu::Buffer)], n, per| {
            let group = bind(gpu,pipe,name,entries);
            let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {label:Some(name),timestamp_writes:None});
            cp.set_pipeline(pipe);
            cp.set_bind_group(0,&group,&[]);
            let (x,y) = grid(n,per);
            cp.dispatch_workgroups(x,y,1);
        };
        let jobs = |encoder: &mut wgpu::CommandEncoder, pipe, name, entries: &[(u32,&wgpu::Buffer)], list: &[[u32;4]], per| -> Result<()> {
            for chunk in list.chunks(16384) {
                let buf = filled(gpu,name,bytemuck::cast_slice(chunk),wgpu::BufferUsages::STORAGE)?;
                let mut bindings = entries.to_vec();
                bindings.push((24,&buf));
                dispatch(encoder,pipe,name,&bindings,chunk.len() as u32,per);
            }
            Ok(())
        };
        let common = [(0,&self.params),(1,&self.instances),(3,&self.lib),(4,&self.offsets),
            (6,&self.cell_keys),(11,&self.prev_keys),(23,&self.original)];
        let mut write = common.to_vec();
        write.extend([(5,&self.cells),(19,&self.colours.rows_buf)]);
        jobs(encoder,&p.write,"expand changed stands",&write,&work.geometry,WG)?;
        jobs(encoder,&p.rekey,"recolour retained cells",&common,&work.appearance,1)?;
        if work.finish {
            dispatch(encoder,&p.finish_count,"publish plant count",&[(0,&self.params),(4,&self.offsets)],1,1);
        }
        jobs(encoder,&p.reset_pages,"reset claim pages",&[(7,&self.bins)],&work.pages,WG)?;
        jobs(encoder,&p.gather,"gather claimants",&[(0,&self.params),(1,&self.instances),(4,&self.offsets),
            (5,&self.cells),(7,&self.bins),(8,&self.bin_cells),(23,&self.original)],&work.members,1)?;
        for chunk in self.update.claim_pages.chunks(16384) {
            let pages = filled(gpu,"claim page ids",bytemuck::cast_slice(chunk),wgpu::BufferUsages::STORAGE)?;
            dispatch(encoder,&p.claim,"resolve local claims",&[(0,&self.params),(5,&self.cells),
                (7,&self.bins),(8,&self.bin_cells),(9,&pages)],chunk.len() as u32,1);
        }
        Ok(())
    }
}

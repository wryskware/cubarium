//! One frozen set of slot and brick jobs, published in queue order. Buffers named by
//! an earlier submission stay alive through wgpu's command buffer references.
use super::*;

/// One group per plant kernel. A fork gets an empty cache: its front and back
/// have different buffers. The submission keeps older groups alive for its own work.
#[derive(Default)]
pub(super) struct PlantGroups(HashMap<wgpu::ComputePipeline, Group>);

impl Clone for PlantGroups {
    fn clone(&self) -> Self { Self::default() }
}

struct Group {
    buffers: Vec<(u32, wgpu::Buffer)>,
    slice: Option<(u32, u64)>,
    view: Option<(u32, wgpu::TextureView)>,
    group: wgpu::BindGroup,
}

impl PlantGroups {
    pub(super) fn bind(&mut self, gpu: &Gpu, pipe: &wgpu::ComputePipeline, label: &str,
        buffers: &[(u32, &wgpu::Buffer)]) -> wgpu::BindGroup {
        self.group(gpu, pipe, label, buffers, None, None)
    }

    pub(super) fn group(&mut self, gpu: &Gpu, pipe: &wgpu::ComputePipeline, label: &str,
        buffers: &[(u32, &wgpu::Buffer)], slice: Option<(u32, u64)>,
        view: Option<(u32, &wgpu::TextureView)>) -> wgpu::BindGroup {
        if let Some(g) = self.0.get(pipe)
            && g.slice == slice && g.view.as_ref().map(|(i,v)| (*i,v)) == view
            && g.buffers.iter().map(|(i,b)| (*i,b)).eq(buffers.iter().copied()) {
            return g.group.clone();
        }
        let mut entries: Vec<_> = buffers.iter().map(|&(binding, buf)| {
            let resource = match slice {
                Some((slot, size)) if slot == binding => wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: buf, offset: 0, size: wgpu::BufferSize::new(size),
                }),
                _ => buf.as_entire_binding(),
            };
            wgpu::BindGroupEntry { binding, resource }
        }).collect();
        if let Some((binding, v)) = view {
            entries.push(wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(v) });
        }
        let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label), layout: &pipe.get_bind_group_layout(0), entries: &entries,
        });
        self.0.insert(pipe.clone(), Group {
            buffers: buffers.iter().map(|&(i,b)| (i,b.clone())).collect(), slice,
            view: view.map(|(i,v)| (i,v.clone())), group: group.clone(),
        });
        group
    }
}

#[cfg(test)]
impl PlantGroups {
    /// Whether a cached group binds `buf`.
    pub(super) fn holds(&self, buf: &wgpu::Buffer) -> bool {
        self.0.values().any(|g| g.buffers.iter().any(|(_, b)| b == buf))
    }
}

/// These lists use arrayLength only to guard surplus invocations. Bind the
/// whole allocation when the dispatch ends exactly at the last item, so the
/// same group works for different list lengths. Multi-row grids can have
/// padding even with one workgroup per job.
pub(super) fn job_slice(binding: u32, count: u32, stride: u64, per: u32) -> Option<(u32, u64)> {
    let (x, y) = grid(count, per);
    let lanes = u64::from(x) * u64::from(y) * u64::from(per);
    (lanes != u64::from(count)).then_some((binding, u64::from(count) * stride))
}

#[test]
fn job_slice_clips_partial_workgroups_and_partial_last_rows() {
    assert_eq!(job_slice(9, ROW, 4, 1), None);
    assert_eq!(job_slice(9, ROW + 1, 4, 1), Some((9, 4 * u64::from(ROW + 1))));
    assert_eq!(job_slice(9, ROW * 2, 4, 1), None);
    assert_eq!(job_slice(24, WG * 2, 16, WG), None);
    assert_eq!(job_slice(24, WG + 1, 16, WG), Some((24, 16 * u64::from(WG + 1))));
}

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

    pub(super) fn plan_update(&mut self, before: &[(u32, GpuInstance)],
        captures: &[[u32; 4]], mark_bricks: bool) -> Work {
        let mut work = Work::default();
        let mut pages = BTreeSet::new();
        let mut edges = BTreeSet::new();
        let fresh: BTreeSet<_> = captures.iter().map(|c| c[0]).collect();
        let from_changed: BTreeSet<_> = self.from_dirty.iter().map(|&(s,_)| s).collect();
        // Batches already arrive in slot order. A whole rebuild also visits unchanged
        // live slots, merging them with the explicit writes (including removals).
        let count = if self.stale { self.slots as usize } else { before.len() };
        let mut changed = before.iter().copied().peekable();
        for i in 0..count {
            let slot = if self.stale { i as u32 } else { before[i].0 };
            let mut r = self.record(slot);
            r.slot = slot;
            let old = match changed.next_if(|write| write.0 == slot) {
                Some((_, old)) => old,
                None if r.alive() => r,
                None => continue,
            };
            self.picks.set(slot,r.alive().then(|| r.stand_id()));
            self.planes.record_moved(&old, &r, self.wrap_z);
            let captured = self.captures.contains_key(&slot);
            let forced = self.force_geometry.remove(&slot);
            if forced || self.stale || ranges::geometry(&self.models, &old, &r, self.moving_captures.contains(&slot)) {
                let bound = self.cells_of(&r) as u32 + self.orphans.get(&slot).copied().unwrap_or(0);
                self.emit_touch(slot);
                self.ranges.update(&self.models, old, r, self.dims, self.wrap_z,
                    fresh.contains(&slot), captured, bound, &mut pages);
                if self.stale || forced || fresh.contains(&slot) || from_changed.contains(&slot)
                    || !ranges::PlantRanges::same_row_inputs(&old, &r) {
                    self.ranges.refresh_rows(&self.models, &r, fresh.contains(&slot), captured);
                }
                work.geometry.push([slot,self.ranges.range(slot).start,0,0]);
            } else if (old.look,old.accent,old.prev_accent,(old.bits >> SPECIES_SHIFT) & 255,settled(&old))
                != (r.look,r.accent,r.prev_accent,(r.bits >> SPECIES_SHIFT) & 255,settled(&r))
                || fresh.contains(&slot) || from_changed.contains(&slot) {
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
                if self.ranges.page_groups(b) != 0 { edges.insert(b); }
            }
        }
        self.dirty_bricks.clear();
        if mark_bricks { self.dirty_bricks.extend(&edges); }
        self.update.dirty_pages = edges.into_iter().collect();
        self.update.geometry_slots = work.geometry.len() as u32;
        self.update.appearance_slots = work.appearance.len() as u32;
        self.update.claim_pages = pages.into_iter().collect();
        work.finish = !work.geometry.is_empty() || self.stale;
        work
    }

    pub(super) fn dispatch_update(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, work: Work) -> Result<()> {
        let p = &self.pipelines;
        // Upload each list before the pass. Clip any padded dispatch to its real jobs.
        let mut staging = Staging::default();
        let mut dispatches = Vec::new();
        let mut prepare = |pipe: &wgpu::ComputePipeline, name: &'static str,
                           entries: &[(u32,&wgpu::Buffer)], binding: u32, words: &[u8], stride: usize, per| -> Result<()> {
            for (index, chunk) in words.chunks(16384 * stride).enumerate() {
                let count = (chunk.len() / stride) as u32;
                let buffer = if index == 0 {
                    self.job_buffers.stage(gpu, &mut staging, name, chunk)
                } else {
                    // Exceptional whole installs can span many chunks. Keep one reusable
                    // chunk per kernel, leaving the rest to their own command buffer.
                    filled(gpu, name, chunk, wgpu::BufferUsages::STORAGE)?
                };
                let mut bindings = entries.to_vec();
                bindings.push((binding, &buffer));
                let slice = job_slice(binding, count, stride as u64, per);
                let group = self.pass_groups.group(gpu, pipe, name, &bindings, slice, None);
                dispatches.push((pipe.clone(), group, grid(count, per)));
            }
            Ok(())
        };
        let common = [(0,&self.params),(1,&self.instances),(3,&self.lib.buffer),(4,&self.offsets),
            (6,&self.cell_keys),(11,&self.prev_keys),(23,&self.original)];
        let mut write = common.to_vec();
        write.extend([(5,&self.cells),(19,&self.colours.rows_buf)]);
        prepare(&p.write, "expand changed stands", &write, 24, bytemuck::cast_slice(&work.geometry), 16, WG)?;
        prepare(&p.rekey, "recolour retained cells", &common, 24, bytemuck::cast_slice(&work.appearance), 16, 1)?;
        prepare(&p.reset_pages, "reset claim pages", &[(7,&self.bins)], 24, bytemuck::cast_slice(&work.pages), 16, WG)?;
        prepare(&p.gather, "gather claimants", &[(0,&self.params),(1,&self.instances),(4,&self.offsets),
            (5,&self.cells),(7,&self.bins),(8,&self.bin_cells),(23,&self.original)], 24, bytemuck::cast_slice(&work.members), 16, 1)?;
        prepare(&p.claim, "resolve local claims", &[(0,&self.params),(5,&self.cells),(7,&self.bins),(8,&self.bin_cells)],
            9, bytemuck::cast_slice(&self.update.claim_pages), 4, 1)?;
        if work.finish {
            let group = self.pass_groups.bind(gpu, &p.finish_count, "publish plant count", &[(0,&self.params),(4,&self.offsets)]);
            // Only the stand write kernel changes the directory read by finish_count.
            dispatches.push((p.finish_count.clone(), group, (1, 1)));
        }
        if !dispatches.is_empty() {
            plant_meter::count("#expand_passes", 1);
            staging.record(gpu, encoder)?;
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("plant revision jobs"), timestamp_writes: None });
            for (pipe, group, (x,y)) in &dispatches {
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(*x, *y, 1);
            }
        }
        Ok(())
    }
}

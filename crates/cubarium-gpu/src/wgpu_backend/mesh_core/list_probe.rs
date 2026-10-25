//! Capture-only readback of the mesh list heads. No copies or waits in the frame path.
use super::*;

impl MeshCore {
    /// The last frame's pixel-list and job-list heads: x/y/z workgroups, then count.
    /// Waits on the GPU; intended for explicit diagnostic tools and captures only.
    pub fn list_dispatches(&self, gpu: &Gpu) -> Result<[[u32; 4]; 2]> {
        let (list, jobs) = if let Some(a) = &self.attached {
            (&a.list, &a.jobs.jobs)
        } else if let Some(t) = &self.targets {
            (&t.list, &t.jobs.jobs)
        } else {
            anyhow::bail!("mesh list probe needs a rendered frame");
        };
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh list probe"),
            size: 32,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.encoder("mesh list probe");
        encoder.copy_buffer_to_buffer(list, 0, &read, 0, 16);
        encoder.copy_buffer_to_buffer(jobs, 0, &read, 16, 16);
        let submission = gpu.queue.submit([encoder.finish()]);
        wait(gpu, submission)?;
        let slice = read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(None, std::time::Duration::from_secs(10))?;
        let mut heads = [[0u32; 4]; 2];
        {
            let bytes = slice
                .get_mapped_range()
                .map_err(|e| anyhow::anyhow!("mesh list probe: {e:?}"))?;
            for (word, value) in heads.iter_mut().flatten().enumerate() {
                *value = u32::from_le_bytes(bytes[word * 4..word * 4 + 4].try_into().unwrap());
            }
        }
        read.unmap();
        let limit = gpu.device.limits().max_compute_workgroups_per_dimension;
        for (name, head) in ["pixels (extraPlan/extra)", "jobs (extraJob)"]
            .into_iter()
            .zip(heads)
        {
            let needed = head[3].div_ceil(64);
            if needed > limit || head[..3].iter().any(|&n| n > limit) {
                eprintln!(
                    "mesh list {name}: {} entries need {needed} workgroups; grid {:?}, dimension limit {limit}",
                    head[3],
                    &head[..3]
                );
            }
        }
        Ok(heads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_list_grid_covers_each_entry_once_across_row_and_old_limit() {
        // CPU reference for the shader's index reconstruction. Read the row width
        // from the shader so this checks its actual grid, including its padded tail.
        let row: u32 = SHADE
            .split("const MS_X_ROW = ")
            .nth(1)
            .unwrap()
            .split('u')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let lanes = 64u32;
        for count in [
            0,
            1,
            lanes - 1,
            lanes,
            lanes + 1,
            row * lanes - 1,
            row * lanes,
            row * lanes + 1,
            65_535 * lanes,
            65_535 * lanes + 1,
        ] {
            let groups = count.div_ceil(lanes);
            let width = groups.min(row);
            let height = groups.div_ceil(row);
            let mut next = 0;
            for y in 0..height {
                for x in 0..width * lanes {
                    let index = y * row * lanes + x;
                    if index < count {
                        assert_eq!(index, next, "gap or duplicate at {count} entries");
                        next += 1;
                    }
                }
            }
            assert_eq!(next, count);
            assert!(width <= 65_535 && height <= 65_535);
        }
    }
}

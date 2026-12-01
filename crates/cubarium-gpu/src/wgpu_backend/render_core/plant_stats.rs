//! Pipeline statistics of the ordinary plant draw, collected during a counted frame.
use super::Gpu;
use anyhow::Result;

/// One plant visibility pass's pipeline statistics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlantStats {
    /// Vertex shader invocations.
    pub vertices: u64,
    /// Primitives the clipper took in (every triangle the vertex stage put out, those it
    /// dropped off screen included).
    pub primitives_in: u64,
    /// Primitives the clipper kept (on screen): what the rasterizer sets up.
    pub primitives_out: u64,
    /// Fragment shader invocations (after the early depth test, in 2x2 quads).
    pub fragments: u64,
}

const STATS: wgpu::PipelineStatisticsTypes = wgpu::PipelineStatisticsTypes::VERTEX_SHADER_INVOCATIONS
    .union(wgpu::PipelineStatisticsTypes::CLIPPER_INVOCATIONS)
    .union(wgpu::PipelineStatisticsTypes::CLIPPER_PRIMITIVES_OUT)
    .union(wgpu::PipelineStatisticsTypes::FRAGMENT_SHADER_INVOCATIONS);
const STATS_BYTES: u64 = 4 * 8;

/// The plant visibility pass's pipeline statistics query (a counted frame's), where the device
/// has [`wgpu::Features::PIPELINE_STATISTICS_QUERY`].
pub(super) struct VisStats {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
}

impl VisStats {
    pub(super) fn new(gpu: &Gpu) -> Option<Self> {
        if !gpu.device.features().contains(wgpu::Features::PIPELINE_STATISTICS_QUERY) {
            return None;
        }
        let set = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("plant visibility statistics"),
            ty: wgpu::QueryType::PipelineStatistics(STATS),
            count: 1,
        });
        let buffer = |label, usage| gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: STATS_BYTES,
            usage,
            mapped_at_creation: false,
        });
        Some(Self {
            set,
            resolve: buffer("plant visibility statistics", wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            read: buffer("plant visibility statistics (read)", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
        })
    }

    pub(super) fn begin(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.begin_pipeline_statistics_query(&self.set, 0);
    }

    /// After the pass: its statistics into the read buffer.
    pub(super) fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.resolve_query_set(&self.set, 0..1, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, STATS_BYTES);
    }

    /// The statistics the last resolved frame wrote (waits on the GPU).
    pub(super) fn read(&self, gpu: &Gpu) -> Result<PlantStats> {
        let slice = self.read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(None, std::time::Duration::from_secs(10))?;
        let v: [u64; 4] = {
            let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("plant statistics: {e:?}"))?;
            std::array::from_fn(|i| u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().unwrap()))
        };
        self.read.unmap();
        Ok(PlantStats { vertices: v[0], primitives_in: v[1], primitives_out: v[2], fragments: v[3] })
    }
}

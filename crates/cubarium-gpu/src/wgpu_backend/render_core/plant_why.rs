//! **PLANT-WHY (2026-12-01): probes of what bounds the plant passes.** Development switches,
//! timing only, never a look: each changes ONE thing about the plant visibility pass or the
//! plant light jobs so a bench arm (`scripts/render-bench/step4-light-world5.py`, the `pw_*`
//! arms) can read which cost moves. None draws a right picture.
//!
//! One probe a process, named by `CUBARIUM_PLANT_WHY` (unset: [`PlantWhy::Off`]). Off, the
//! plant and cull sources are exactly today's ([`PlantWhy::edit_plant`] returns them
//! unchanged) and the frame records exactly today's passes, so the switch costs nothing.
//! The shader probes are text edits made when the sources are composed; each edit's anchor must
//! occur exactly once, so a probe can never silently stop applying.
//!
//! [`VisStats`] measures cell and far-block draws with the ordinary visibility pipelines.
//! Grown models share the layer and contribute to shade counts, outside that query.
#![forbid(unsafe_code)]

use std::sync::OnceLock;

use anyhow::{Result, bail, ensure};

use super::super::Gpu;

/// The environment variable naming the probe.
pub const ENV: &str = "CUBARIUM_PLANT_WHY";

/// One probe of the plant passes (see each variant), or none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlantWhy {
    /// Today's passes.
    #[default]
    Off,
    /// Every other plant stand (odd slots) left out by the cull (and by the vertex stage
    /// where the cull draws every cell): vertices and fragments both about halve.
    HalfStands,
    /// Every plant face drawn at a tenth of its size about its cell's centre, after every
    /// decision the vertex stage makes: the same vertices, primitives and draws, few fragments.
    TinyPrims,
    /// The visibility fragment stage writes depth only: no sample words (the target's writes
    /// masked off), no cell reads, no glyph test, no discard.
    DepthOnly,
    /// The visibility fragment stage writes a sample word from the face alone: colour and
    /// depth writes as today, no cell reads, no glyph test, no discard.
    FlatFragment,
    /// Only the wrap copy holding the eye is drawn (the cull still lists every lap).
    OneLap,
    /// The vertex stage takes each cell's box at rest (no sway, no growth scaling) and no
    /// cell as a drape cord.
    NoVertexWork,
    /// The vertex stage's box and covered-face test each made twice (the second on the same
    /// cell through an index the compiler cannot prove equal), the results kept from the first.
    VertexTwice,
    /// The vertex stage skips its covered-face test (more primitives and fragments drawn).
    NoWitness,
    /// The visibility pass records no draw (its clears and the cull stay): the fixed part.
    NoDraw,
    /// Omit the cell and far-block draws. Grown models keep their usual handovers.
    NoCoarse,
    /// Omit the grown model draws. Cells normally hidden by those models stay hidden.
    NoFine,
    /// The light jobs light every other workgroup of 64 listed squares (the rest black).
    JobsHalf,
    /// The plant passes light without the sun query (sun 0: ambient only).
    NoSun,
    /// The job list built and every job dispatched, none lit (black).
    JobsListOnly,
}

impl PlantWhy {
    pub const ALL: [PlantWhy; 15] = [
        Self::Off,
        Self::HalfStands,
        Self::TinyPrims,
        Self::DepthOnly,
        Self::FlatFragment,
        Self::OneLap,
        Self::NoVertexWork,
        Self::VertexTwice,
        Self::NoWitness,
        Self::NoDraw,
        Self::NoCoarse,
        Self::NoFine,
        Self::JobsHalf,
        Self::NoSun,
        Self::JobsListOnly,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::HalfStands => "half_stands",
            Self::TinyPrims => "tiny_prims",
            Self::DepthOnly => "depth_only",
            Self::FlatFragment => "flat_frag",
            Self::OneLap => "one_lap",
            Self::NoVertexWork => "no_vertex_work",
            Self::VertexTwice => "vertex_twice",
            Self::NoWitness => "no_witness",
            Self::NoDraw => "no_draw",
            Self::NoCoarse => "no_coarse",
            Self::NoFine => "no_fine",
            Self::JobsHalf => "jobs_half",
            Self::NoSun => "no_sun",
            Self::JobsListOnly => "jobs_list_only",
        }
    }

    /// The probe `value` names (empty: off).
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        if value.is_empty() {
            return Ok(Self::Off);
        }
        match Self::ALL.iter().find(|p| p.name() == value) {
            Some(p) => Ok(*p),
            None => bail!("{ENV}={value:?}: choose one of {}", Self::ALL.map(Self::name).join(", ")),
        }
    }

    /// This process's probe, from [`ENV`] (read once; an unknown name panics, so a typo never
    /// runs as today's passes).
    pub fn get() -> Self {
        static PROBE: OnceLock<PlantWhy> = OnceLock::new();
        *PROBE.get_or_init(|| {
            let value = std::env::var(ENV).unwrap_or_default();
            Self::parse(&value).unwrap_or_else(|e| panic!("{e}"))
        })
    }

    /// The edits this probe makes to the composed plant source (`life::plant_source_for`):
    /// (anchor, replacement), each anchor once.
    fn plant_edits(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::HalfStands => &[(
                "    if (plantScale(c) <= 0.0) { return plantCull(); }\n",
                "    if (plantScale(c) <= 0.0) { return plantCull(); }\n    if ((plantOf(c) & 1u) != 0u) { return plantCull(); }\n",
            )],
            // SHADOW-MAP (2026-12-01): the plant vertex shader projects through lifeProject.
            Self::TinyPrims => &[(
                "    out.position = lifeProject(p);\n    out.vId = (u32(inst)",
                "    out.position = lifeProject(ctr + (p - ctr) * 0.1);\n    out.vId = (u32(inst)",
            )],
            Self::DepthOnly => &[(VIS_BODY, "fn rcPlantVis(in: PlantV) -> @location(0) vec2<u32> {\n    return vec2(1u, 0u);\n}\n")],
            Self::FlatFragment => &[(
                VIS_BODY,
                "fn rcPlantVis(in: PlantV) -> @location(0) vec2<u32> {\n    return plantIdPack((in.vId >> 3u) + 1u, in.vId & 7u, in.vDepth);\n}\n",
            )],
            Self::NoVertexWork => &[
                (BOX, "    ctr = vec3<f32>(plantCellAt(c)) + 0.5;\n    h = 0.5;\n    ctr.x += f32(pc.k.z) * life.k.x;\n"),
                ("    let cord = plantCord(c, v);\n", "    let cord = false;\n"),
            ],
            Self::VertexTwice => &[
                (
                    BOX,
                    "    plantBox(c, &ctr, &h);\n    let pwZero = u32(pc.k.y) >> 16u;\n    var pwCtr: vec3<f32>;\n    var pwH: f32;\n    plantBox(cells[u32(inst) ^ pwZero], &pwCtr, &pwH);\n    ctr = bitcast<vec3<f32>>(bitcast<vec3<u32>>(ctr) | (bitcast<vec3<u32>>(pwCtr) & vec3(pwZero)));\n    h = bitcast<f32>(bitcast<u32>(h) | (bitcast<u32>(pwH) & pwZero));\n    ctr.x += f32(pc.k.z) * life.k.x;\n",
                ),
                (
                    WITNESS,
                    "    let pwTwice = coveredPlantFace(instanceIndex ^ pwZero, cells[u32(inst) ^ pwZero], ni, fc, h);\n    if (compact && !cord && (coveredPlantFace(instanceIndex, c, ni, fc, h) || (u32(pwTwice) & pwZero) != 0u)) { return plantCull(); }\n",
                ),
            ],
            Self::NoWitness => &[(WITNESS, "")],
            Self::JobsHalf => &[(
                JOB_LIGHT,
                "    var drawn = true;\n    if (((index >> 6u) & 1u) == 0u) { drawn = plantTexelShade(a.x, a.y, bitcast<f32>(a.z), &rgb); }\n",
            )],
            Self::JobsListOnly => &[(JOB_LIGHT, "    let drawn = true;\n")],
            Self::NoSun => &[
                ("            sun = rcSun(f.pc, o);\n            RC_SUNS += 1u;\n", "            sun = 0.0;\n"),
                ("        sun = rcSun(p + n * PF_LIFT, c);\n        RC_SUNS += 1u;\n", "        sun = 0.0;\n"),
            ],
            Self::Off | Self::OneLap | Self::NoDraw | Self::NoCoarse | Self::NoFine => &[],
        }
    }

    /// The edits this probe makes to `life_cull.wgsl`.
    fn cull_edits(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::HalfStands => &[
                (
                    "        let eligible = live && !(cullScale(c) <= 0.0) && !hiddenEverywhere(hiddenIndex);\n",
                    "        let eligible = live && !(cullScale(c) <= 0.0) && !hiddenEverywhere(hiddenIndex) && (c.y & 1u) == 0u;\n",
                ),
                (
                    "    if (cullScale(c) <= 0.0 || hiddenOn(c, j) || farCovered(c, j)) { return false; }\n",
                    "    if (cullScale(c) <= 0.0 || hiddenOn(c, j) || farCovered(c, j) || (c.y & 1u) != 0u) { return false; }\n",
                ),
            ],
            _ => &[],
        }
    }

    /// The composed plant source with this probe's edits (unchanged when it makes none).
    pub fn edit_plant(self, source: String) -> Result<String> {
        apply(source, self.plant_edits(), "the plant source")
    }

    /// The plant cull's source with this probe's edits (unchanged when it makes none).
    pub fn edit_cull(self, source: &str) -> Result<String> {
        apply(source.to_owned(), self.cull_edits(), "the plant cull")
    }

    /// The visibility target's writes: none under [`Self::DepthOnly`], all otherwise.
    pub fn sample_writes(self) -> wgpu::ColorWrites {
        if self == Self::DepthOnly { wgpu::ColorWrites::empty() } else { wgpu::ColorWrites::ALL }
    }

    /// The draw probes keep the ordinary far cover and fine visibility filter.
    pub(super) fn keeps_visibility_culls(self) -> bool {
        matches!(self, Self::Off | Self::NoDraw | Self::NoCoarse | Self::NoFine)
    }

    /// The coarse draws include both cells and far blocks.
    pub(super) fn draws_coarse(self) -> bool {
        !matches!(self, Self::NoDraw | Self::NoCoarse)
    }

    /// Whether the grown models draw into the plant layer.
    pub(super) fn draws_fine(self) -> bool {
        !matches!(self, Self::NoDraw | Self::NoFine)
    }

    /// Draw cells on this lap. [`Self::OneLap`] chooses the eye's lap, or the first if absent.
    pub fn draws_lap(self, lap: (i32, i32), eye: (i32, i32), laps: &[(i32, i32)]) -> bool {
        match self {
            Self::OneLap => {
                if laps.contains(&eye) { lap == eye } else { laps.first() == Some(&lap) }
            }
            _ => self.draws_coarse(),
        }
    }
}

/// `rcPlantVis` as today.
const VIS_BODY: &str = "fn rcPlantVis(in: PlantV) -> @location(0) vec2<u32> {
    rcSetup();
    if (plantHandedOver(in.position.xy, in.vId >> 3u)) { discard; }
    var out: vec2<u32>;
    var holeFree = false;
    if (!plantVisOf(in, &out, &holeFree)) { discard; }
    return out;
}
";
/// `rcPlantVert`'s box (the two lines `plantFaceZ`'s and the witness's boxes do not share).
const BOX: &str = "    plantBox(c, &ctr, &h);\n    ctr.x += f32(pc.k.z) * life.k.x;\n";
/// `rcPlantVert`'s covered-face test.
const WITNESS: &str = "    if (compact && !cord && coveredPlantFace(instanceIndex, c, ni, fc, h)) { return plantCull(); }\n";
/// `rcPlantJob`'s lighting of its square.
const JOB_LIGHT: &str = "    let drawn = plantTexelShade(a.x, a.y, bitcast<f32>(a.z), &rgb);\n";

fn apply(source: String, edits: &[(&str, &str)], what: &str) -> Result<String> {
    apply_for(ENV, source, edits, what)
}

/// `edits` (anchor, replacement) made to `source`, each anchor exactly once (FIGURE-WHY's
/// probes too, named by `env` in the error).
pub(super) fn apply_for(env: &str, mut source: String, edits: &[(&str, &str)], what: &str) -> Result<String> {
    for (anchor, replacement) in edits {
        let n = source.matches(anchor).count();
        ensure!(n == 1, "{env}: {what} holds {n} copies of the anchor {anchor:?}, not one");
        source = source.replacen(anchor, replacement, 1);
    }
    Ok(source)
}

/// Pipeline statistics for plant cells and far blocks only. The query ends before grown
/// models draw into the shared layer. FIGURE-WHY also uses this type for animal draws.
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
/// A query resolved alone lands at a multiple of this ([`wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT`]).
const RESOLVE_STRIDE: u64 = wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT;

/// The plant visibility pass's pipeline statistics query (a counted frame's), where the device
/// has [`wgpu::Features::PIPELINE_STATISTICS_QUERY`]. FIGURE-WHY: `n` queries in one set (the
/// plants' one; the animals' one a layer and model kind), each read back on its own.
pub(super) struct VisStats {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    n: u32,
}

impl VisStats {
    pub(super) fn new(gpu: &Gpu) -> Option<Self> {
        Self::with(gpu, "plant visibility statistics", 1)
    }

    /// `n` queries labelled `label` (`None` without statistics queries on the device).
    pub(super) fn with(gpu: &Gpu, label: &str, n: u32) -> Option<Self> {
        if !gpu.device.features().contains(wgpu::Features::PIPELINE_STATISTICS_QUERY) {
            return None;
        }
        let set = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some(label),
            ty: wgpu::QueryType::PipelineStatistics(STATS),
            count: n,
        });
        let buffer = |label: &str, size, usage| gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        });
        // Room for each query alone at a resolve's offset alignment ([`Self::resolve_some`]).
        let resolve_bytes = RESOLVE_STRIDE * u64::from(n);
        Some(Self {
            set,
            resolve: buffer(label, resolve_bytes, wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST),
            read: buffer(&format!("{label} (read)"), STATS_BYTES * u64::from(n), wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            n,
        })
    }

    pub(super) fn begin(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.begin_at(pass, 0);
    }

    /// Query `i` begins in `pass` (end it before the next begins).
    pub(super) fn begin_at(&self, pass: &mut wgpu::RenderPass<'_>, i: u32) {
        debug_assert!(i < self.n);
        pass.begin_pipeline_statistics_query(&self.set, i);
    }

    /// After the pass: its statistics into the read buffer (every query must have been
    /// written this frame).
    pub(super) fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.resolve_query_set(&self.set, 0..self.n, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, STATS_BYTES * u64::from(self.n));
    }

    /// After the passes: the queries `written` marks into the read buffer, the others zero
    /// (a query never begun this frame is not resolved).
    pub(super) fn resolve_some(&self, encoder: &mut wgpu::CommandEncoder, written: &[bool]) {
        encoder.clear_buffer(&self.resolve, 0, None);
        for i in 0..self.n {
            if written.get(i as usize).copied().unwrap_or(false) {
                encoder.resolve_query_set(&self.set, i..i + 1, &self.resolve, RESOLVE_STRIDE * u64::from(i));
            }
            encoder.copy_buffer_to_buffer(&self.resolve, RESOLVE_STRIDE * u64::from(i), &self.read, STATS_BYTES * u64::from(i), STATS_BYTES);
        }
    }

    /// The statistics the last resolved frame wrote (waits on the GPU).
    pub(super) fn read(&self, gpu: &Gpu) -> Result<PlantStats> {
        Ok(self.read_all(gpu)?[0])
    }

    /// Every query's statistics, in order (waits on the GPU).
    pub(super) fn read_all(&self, gpu: &Gpu) -> Result<Vec<PlantStats>> {
        let slice = self.read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(None, std::time::Duration::from_secs(10))?;
        let all = {
            let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("pipeline statistics: {e:?}"))?;
            bytes.chunks_exact(STATS_BYTES as usize).map(|q| {
                let v: [u64; 4] = std::array::from_fn(|i| u64::from_le_bytes(q[8 * i..8 * i + 8].try_into().unwrap()));
                PlantStats { vertices: v[0], primitives_in: v[1], primitives_out: v[2], fragments: v[3] }
            }).collect()
        };
        self.read.unmap();
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_value_is_off_and_every_name_reads_back() {
        assert_eq!(PlantWhy::default(), PlantWhy::Off);
        assert_eq!(PlantWhy::parse("").unwrap(), PlantWhy::Off);
        for p in PlantWhy::ALL {
            assert_eq!(PlantWhy::parse(p.name()).unwrap(), p);
        }
        assert!(PlantWhy::parse("half_stand").is_err());
    }

    #[test]
    fn off_leaves_the_sources_and_the_draws_as_they_are() {
        let plant = super::super::life::plant_source_for(true).unwrap();
        assert_eq!(PlantWhy::Off.edit_plant(plant.clone()).unwrap(), plant);
        let cull = crate::wgpu_backend::life_feed::cull_source();
        assert_eq!(PlantWhy::Off.edit_cull(&cull).unwrap(), cull);
        assert_eq!(PlantWhy::Off.sample_writes(), wgpu::ColorWrites::ALL);
        let laps = [(-1, 0), (0, 0), (1, 0)];
        assert!(laps.iter().all(|&l| PlantWhy::Off.draws_lap(l, (0, 0), &laps)));
    }

    #[test]
    fn no_sun_removes_the_query_and_count_from_both_plant_models() {
        let ordinary = super::super::life::plant_source_for(true).unwrap();
        let probe = PlantWhy::NoSun.edit_plant(ordinary.clone()).unwrap();
        for name in ["rcLit", "plantFineLit"] {
            for (source, expected) in [(&ordinary, 1), (&probe, 0)] {
                let start = format!("fn {name}(");
                let body = source.split_once(start.as_str()).unwrap().1.split_once("\n}").unwrap().0;
                assert_eq!(body.matches("rcSun(").count(), expected, "{name} queries");
                assert_eq!(body.matches("RC_SUNS +=").count(), expected, "{name} counts");
            }
        }
    }

    #[test]
    fn every_probe_changes_what_it_names_and_its_sources_validate() {
        let cull = crate::wgpu_backend::life_feed::cull_source();
        let sources = |feed: bool| {
            #[cfg_attr(not(feature = "rtx"), allow(unused_mut))]
            let mut all = vec![super::super::life::plant_source_for(feed).unwrap()];
            // The hardware sun's plant source: the same edits, made before its sun is added.
            #[cfg(feature = "rtx")]
            all.push(super::super::life::plant_hw_source_for(feed).unwrap());
            all
        };
        for p in PlantWhy::ALL {
            for (feed, today) in [false, true].into_iter().flat_map(|f| sources(f).into_iter().map(move |s| (f, s))) {
                let edited = p.edit_plant(today.clone()).unwrap_or_else(|e| panic!("{p:?}: {e}"));
                assert_eq!(edited != today, !p.plant_edits().is_empty(), "{p:?} feed {feed}");
                let module = naga::front::wgsl::parse_str(&edited).unwrap_or_else(|e| panic!("{p:?}: {}", e.emit_to_string(&edited)));
                naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                    .validate(&module)
                    .unwrap_or_else(|e| panic!("{p:?} feed {feed}: {e:?}"));
            }
            let edited = p.edit_cull(&cull).unwrap();
            assert_eq!(edited != cull, p == PlantWhy::HalfStands, "{p:?}");
            let module = naga::front::wgsl::parse_str(&edited).unwrap();
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{p:?} cull: {e:?}"));
        }
    }

    #[test]
    fn draw_probes_keep_visibility_culls_and_skip_only_the_named_draws() {
        let laps = [(0, 0), (1, 0)];
        for (name, coarse, fine) in [
            ("off", true, true),
            ("no_coarse", false, true),
            ("no_fine", true, false),
            ("no_draw", false, false),
        ] {
            let probe = PlantWhy::parse(name).unwrap();
            assert!(probe.keeps_visibility_culls(), "{name}");
            assert_eq!(probe.draws_coarse(), coarse, "{name} far blocks");
            assert_eq!(probe.draws_fine(), fine, "{name} grown models");
            for lap in laps {
                assert_eq!(probe.draws_lap(lap, (0, 0), &laps), coarse, "{name} cells {lap:?}");
            }
        }
    }

    #[test]
    fn one_lap_draws_the_eyes_lap_and_no_draw_none() {
        let laps = [(-1, 0), (0, 0), (1, 0)];
        let drawn = |p: PlantWhy, eye| laps.iter().filter(|&&l| p.draws_lap(l, eye, &laps)).copied().collect::<Vec<_>>();
        assert_eq!(drawn(PlantWhy::OneLap, (1, 0)), [(1, 0)]);
        assert_eq!(drawn(PlantWhy::OneLap, (5, 0)), [(-1, 0)]);
        assert!(drawn(PlantWhy::NoDraw, (0, 0)).is_empty());
        assert_eq!(drawn(PlantWhy::HalfStands, (0, 0)), laps);
    }
}

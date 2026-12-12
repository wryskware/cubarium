//! **FIGURE-WHY (2026-12-01): probes of what bounds the animal pass** (`free_figures`: the
//! body cubes, the fine models and their LIVE faces drawn into the two animal layers, then the
//! composite). Development switches, timing only, never a look: each changes ONE thing so a
//! bench arm (`scripts/render-bench/step4-light-world5.py`, the `fw_*` arms) can read which
//! cost moves. None draws a right picture. PLANT-WHY's method ([`super::plant_why`]).
//!
//! One probe a process, named by `CUBARIUM_FIGURE_WHY` (unset: [`FigureWhy::Off`]). Off, the
//! animal sources are exactly today's (the edits are empty) and every draw hook hands back
//! today's draw unchanged, so the switch costs nothing. Shader probes are text edits made when
//! the sources are composed ([`super::life::figure_source`], [`super::fine::fine_source`],
//! [`super::fine_live::live_draw_source`]); each anchor must occur exactly once.
//!
//! [`FigureStats`]: a counted frame's pipeline statistics of the animal layers as the timed
//! frames draw them, by model kind (the body cubes; the fine models with their LIVE faces).
#![forbid(unsafe_code)]

use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};

use super::plant_why::{PlantStats, apply_for};

/// The environment variable naming the probe.
pub const ENV: &str = "CUBARIUM_FIGURE_WHY";

/// The distance bands the counted frame splits the body cubes into, by how far they are in the
/// picture's terms: the pixels a world voxel spans at the tile's anchor on its lap
/// ([`super::fine::px_per_voxel`]), below each edge and from the last up. (World 5's orbit
/// sees every body from more than 256 voxels, so bands of voxels from the eye say nothing.)
pub const BAND_EDGES: [f32; 4] = [0.5, 1.0, 2.0, 4.0];
/// [`FigureWhy::NearOnly`]: body cubes whose world voxel spans fewer pixels than this are not
/// drawn. (World 5's orbit at 2560x1440, counted on the RTX 5080: none under 1 px a voxel,
/// 38 % from 1 to 2, 56 % from 2 to 4, 6 % from 4 up; so 2 leaves out the farthest third.)
pub const NEAR_PX: f32 = 2.0;

/// The band (index into `BAND_EDGES.len() + 1` bands) of a body drawn at `px` pixels a voxel.
pub fn band(px: f32) -> usize {
    BAND_EDGES.iter().position(|&edge| px < edge).unwrap_or(BAND_EDGES.len())
}

/// One probe of the animal pass (see each variant), or none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FigureWhy {
    /// Today's pass.
    #[default]
    Off,
    /// No animal draws at all (body cubes, fine, LIVE): the layers' clears, the per-cube sun
    /// pass where it runs and the composite stay. The fixed part.
    NoDraw,
    /// The body cubes' draws left out (the fine models and LIVE faces drawn).
    NoCoarse,
    /// The fine models' and LIVE faces' draws left out (the body cubes drawn; the figures a
    /// fine model stands in for stay undrawn).
    NoFine,
    /// Every animal face (body cubes, fine, LIVE) drawn at a tenth of its size about its middle,
    /// after every decision the vertex stage makes: the same vertices, primitives and draws,
    /// few fragments.
    Tiny,
    /// The animal fragment stages ask no sun (sun 0): no march, no sun maps.
    NoSun,
    /// The sun call stays in the animal fragment stages (their registers as today) but no lane
    /// runs it: a branch on a zero the compiler cannot prove (sun 0).
    SunDormant,
    /// Each animal sun asked twice, the first answer kept (the second at a point the compiler
    /// cannot prove the same).
    SunTwice,
    /// The animal fragment stages write a flat colour and the figure id: no reads, no occluder
    /// test, no discard, no light.
    FlatFrag,
    /// Each body-cube draw's instances halved (its first half), each fine draw's faces halved;
    /// the draws as many (LIVE's indirect draws unchanged).
    Half,
    /// The body cubes' and fine models' vertex stages place each corner twice (the second
    /// through an index the compiler cannot prove equal), the first kept (LIVE unchanged).
    VertexTwice,
    /// Every body-cube draw of two or more instances, and every fine draw of two or more faces,
    /// made as two draws of its halves: the draws about twice, nothing else.
    SplitDraws,
    /// After the first frame that uploads them, the body cubes' buffers and the fine models'
    /// entries and bones are not uploaded again (the frames draw the first one's data).
    StillUploads,
    /// Body cubes drawn at fewer than [`NEAR_PX`] pixels a world voxel are not drawn.
    NearOnly,
}

impl FigureWhy {
    pub const ALL: [FigureWhy; 14] = [
        Self::Off,
        Self::NoDraw,
        Self::NoCoarse,
        Self::NoFine,
        Self::Tiny,
        Self::NoSun,
        Self::SunDormant,
        Self::SunTwice,
        Self::FlatFrag,
        Self::Half,
        Self::VertexTwice,
        Self::SplitDraws,
        Self::StillUploads,
        Self::NearOnly,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::NoDraw => "no_draw",
            Self::NoCoarse => "no_coarse",
            Self::NoFine => "no_fine",
            Self::Tiny => "tiny",
            Self::NoSun => "no_sun",
            Self::SunDormant => "sun_dormant",
            Self::SunTwice => "sun_twice",
            Self::FlatFrag => "flat_frag",
            Self::Half => "half",
            Self::VertexTwice => "vertex_twice",
            Self::SplitDraws => "split_draws",
            Self::StillUploads => "still_uploads",
            Self::NearOnly => "near_only",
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
    /// runs as today's pass).
    pub fn get() -> Self {
        static PROBE: OnceLock<FigureWhy> = OnceLock::new();
        *PROBE.get_or_init(|| {
            let value = std::env::var(ENV).unwrap_or_default();
            Self::parse(&value).unwrap_or_else(|e| panic!("{e}"))
        })
    }

    /// The edits to the body cubes' source (`rcore_figure.wgsl` composed).
    fn figure_edits(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Tiny => &[(FIG_POSITION, "    out.position = lifeProject(o + 0.5 * (pu + pv) + (q - o - 0.5 * (pu + pv)) * 0.1);\n")],
            Self::NoSun => &[(FIG_SUN, "            sun = 0.0;\n")],
            Self::SunDormant => &[(
                FIG_SUN,
                "            if ((u32(pc.k.y) >> 16u) != 0u) {\n                if (SHADOWS) { figSuns += 1u; }\n                sun = rcSun(p + n * 0.01, c);\n            }\n",
            )],
            Self::SunTwice => &[(
                FIG_SUN,
                "            if (SHADOWS) { figSuns += 1u; }\n            sun = rcSun(p + n * 0.01, c);\n            let fwZero = u32(pc.k.y) >> 16u;\n            let fwTwice = rcSun(p + n * (0.01 + f32(fwZero)), c);\n            sun = bitcast<f32>(bitcast<u32>(sun) | (bitcast<u32>(fwTwice) & fwZero));\n",
            )],
            Self::FlatFrag => &[(
                "fn rcFigFrag(f: FigV) -> FigOut {\n    return rcFigShade(f, -1.0);\n}\n",
                "fn rcFigFrag(f: FigV) -> FigOut {\n    return FigOut(vec4(0.5, 0.5, 0.5, 1.0), f.vFig + 1u, vec4(0.0));\n}\n",
            )],
            Self::VertexTwice => &[(
                "    let q = figPoint(t, row, base, c, y0, y1, face, ab);\n",
                "    var q = figPoint(t, row, base, c, y0, y1, face, ab);\n    let fwZero = u32(pc.k.y) >> 16u;\n    let fwT = tiles[u32(pc.k.x) ^ fwZero];\n    let fwCell = vox[instanceIndex ^ fwZero];\n    let fwRow = boneRow(fwT, fwCell.y);\n    let fwN = normalize(figDir(fwT, fwRow, FACE_N[face]));\n    let fwSpan = figSpan(fwT, fwCell);\n    let fwC = figCellPoint(fwCell);\n    let fwBase = figBase(fwT, pc.k.zw);\n    let fwO = figPoint(fwT, fwRow, fwBase, fwC, fwSpan.x, fwSpan.y, face, vec2(0.0, 1.0));\n    let fwU = figPoint(fwT, fwRow, fwBase, fwC, fwSpan.x, fwSpan.y, face, vec2(1.0, 1.0)) - fwO;\n    let fwV = figPoint(fwT, fwRow, fwBase, fwC, fwSpan.x, fwSpan.y, face, vec2(0.0, 0.0)) - fwO;\n    let fwQ = figPoint(fwT, fwRow, fwBase, fwC, fwSpan.x, fwSpan.y, face, ab) + fwN + fwU + fwV;\n    q = bitcast<vec3<f32>>(bitcast<vec3<u32>>(q) | (bitcast<vec3<u32>>(fwQ) & vec3(fwZero)));\n",
            )],
            _ => &[],
        }
    }

    /// The edits to the fine models' source (`rcore_fine.wgsl` composed).
    fn fine_edits(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Tiny => &[(FINE_POSITION, "    out.position = lifeCamClip(fc.mid + (q - fc.mid) * 0.1);\n    out.vWorld = q;\n    out.vFace = vec2(ab.x, 1.0 - ab.y);\n    out.vInfo = vec4(fc.toRow")],
            Self::NoSun => &[(FINE_SUN, "        sun = 0.0;\n")],
            Self::SunDormant => &[(FINE_SUN, "        if ((u32(pc.k.y) >> 16u) != 0u) { sun = rcSun(p + n * FINE_LIFT, c); }\n")],
            Self::SunTwice => &[(
                FINE_SUN,
                "        sun = rcSun(p + n * FINE_LIFT, c);\n        let fwZero = u32(pc.k.y) >> 16u;\n        let fwTwice = rcSun(p + n * (FINE_LIFT + f32(fwZero)), c);\n        sun = bitcast<f32>(bitcast<u32>(sun) | (bitcast<u32>(fwTwice) & fwZero));\n",
            )],
            Self::FlatFrag => &[(
                "fn rcFineFrag(f: FineV) -> FineOut {\n    rcSetup();\n",
                "fn rcFineFrag(f: FineV) -> FineOut {\n    if (true) { return FineOut(vec4(0.5, 0.5, 0.5, 1.0), u32(f.vInfo.w), vec4(0.0)); }\n    rcSetup();\n",
            )],
            Self::VertexTwice => &[(
                "    let e = fineCameraEntry(instanceIndex);\n    let fc = fineCorner(e, vertexIndex);\n    if (fc.cull || !lifeFacing(fc.n, fc.mid) || fineInSolid(fc.cell)) { return fineCull(); }\n",
                "    let e = fineCameraEntry(instanceIndex);\n    var fc = fineCorner(e, vertexIndex);\n    let fwZero = u32(pc.k.y) >> 16u;\n    let fwFc = fineCorner(fineCameraEntry(instanceIndex ^ fwZero), vertexIndex ^ fwZero);\n    fc.q = bitcast<vec3<f32>>(bitcast<vec3<u32>>(fc.q) | (bitcast<vec3<u32>>(fwFc.q + fwFc.n + fwFc.mid) & vec3(fwZero)));\n    if (fc.cull || !lifeFacing(fc.n, fc.mid) || fineInSolid(fc.cell)) { return fineCull(); }\n",
            )],
            _ => &[],
        }
    }

    /// The edits to the LIVE faces' source (`rcore_fine_live.wgsl` composed).
    fn live_edits(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Tiny => &[(LIVE_POSITION, "    out.position = lifeCamClip(mid + (q - mid) * 0.1);\n    out.vWorld = q;\n    out.vFace = vec2(ab.x, 1.0 - ab.y);\n    out.vInfo = vec4(w.z")],
            Self::NoSun => &[(LIVE_SUN, "        sun = 0.0;\n")],
            Self::SunDormant => &[(LIVE_SUN, "        if ((u32(lv.k.x) >> 16u) != 0u) { sun = rcSun(p + n * LIVE_LIFT, c); }\n")],
            Self::SunTwice => &[(
                LIVE_SUN,
                "        sun = rcSun(p + n * LIVE_LIFT, c);\n        let fwZero = u32(lv.k.x) >> 16u;\n        let fwTwice = rcSun(p + n * (LIVE_LIFT + f32(fwZero)), c);\n        sun = bitcast<f32>(bitcast<u32>(sun) | (bitcast<u32>(fwTwice) & fwZero));\n",
            )],
            Self::FlatFrag => &[(
                "fn rcLiveFrag(f: LiveV) -> LiveOut {\n    rcSetup();\n",
                "fn rcLiveFrag(f: LiveV) -> LiveOut {\n    if (true) { return LiveOut(vec4(0.5, 0.5, 0.5, 1.0), f.vInfo.w, vec4(0.0)); }\n    rcSetup();\n",
            )],
            _ => &[],
        }
    }

    /// The composed body-cube source with this probe's edits (unchanged when it makes none).
    pub fn edit_figure(self, source: String) -> Result<String> {
        apply_for(ENV, source, self.figure_edits(), "the animal source")
    }

    /// The composed fine source with this probe's edits (unchanged when it makes none).
    pub fn edit_fine(self, source: String) -> Result<String> {
        apply_for(ENV, source, self.fine_edits(), "the fine source")
    }

    /// The composed LIVE draw source with this probe's edits (unchanged when it makes none).
    pub fn edit_live(self, source: String) -> Result<String> {
        apply_for(ENV, source, self.live_edits(), "the LIVE draw source")
    }

    /// Whether the body cubes are drawn.
    pub fn draws_coarse(self) -> bool {
        !matches!(self, Self::NoDraw | Self::NoCoarse)
    }

    /// Whether the fine models and LIVE faces are drawn.
    pub fn draws_fine(self) -> bool {
        !matches!(self, Self::NoDraw | Self::NoFine)
    }

    /// Whether a body-cube tile drawn at `px` pixels a world voxel is drawn.
    pub fn draws_at(self, px: f32) -> bool {
        self != Self::NearOnly || px >= NEAR_PX
    }

    /// The instance ranges one body-cube draw of `first..first + count` is made as: itself
    /// (today's), its first half ([`Self::Half`]) or its two halves ([`Self::SplitDraws`]).
    pub fn coarse_draws(self, first: u32, count: u32) -> [Option<Range<u32>>; 2] {
        let [a, b] = self.halves(count);
        [a.map(|r| first + r.start..first + r.end), b.map(|r| first + r.start..first + r.end)]
    }

    /// The face ranges one fine draw of `faces` faces is made as (as [`Self::coarse_draws`]).
    pub fn fine_faces(self, faces: u32) -> [Option<Range<u32>>; 2] {
        self.halves(faces)
    }

    fn halves(self, n: u32) -> [Option<Range<u32>>; 2] {
        let half = n.div_ceil(2);
        match self {
            Self::Half => [Some(0..half), None],
            Self::SplitDraws if n >= 2 => [Some(0..half), Some(half..n)],
            _ => [Some(0..n), None],
        }
    }

    /// Whether this frame uploads the body cubes' buffers: always, but under
    /// [`Self::StillUploads`] only until a frame has.
    pub fn uploads_coarse(self) -> bool {
        static DONE: AtomicBool = AtomicBool::new(false);
        self != Self::StillUploads || !DONE.swap(true, Ordering::Relaxed)
    }

    /// As [`Self::uploads_coarse`], the fine models' entries and bones.
    pub fn uploads_fine(self) -> bool {
        static DONE: AtomicBool = AtomicBool::new(false);
        self != Self::StillUploads || !DONE.swap(true, Ordering::Relaxed)
    }
}

/// SHADOW-MAP (2026-12-01): `rcFigVert`'s clip position comes from lifeProject.
const FIG_POSITION: &str = "    out.position = lifeProject(q);\n";
/// `rcFigLit`'s march.
const FIG_SUN: &str = "            if (SHADOWS) { figSuns += 1u; }\n            sun = rcSun(p + n * 0.01, c);\n";
/// `rcFineVert`'s clip position (and what follows it, which only the camera's vertex stage has).
const FINE_POSITION: &str = "    out.position = lifeCamClip(q);\n    out.vWorld = q;\n    out.vFace = vec2(ab.x, 1.0 - ab.y);\n    out.vInfo = vec4(fc.toRow";
/// `fineLit`'s march.
const FINE_SUN: &str = "        sun = rcSun(p + n * FINE_LIFT, c);\n";
/// `rcLiveVert`'s clip position.
const LIVE_POSITION: &str = "    out.position = lifeCamClip(q);\n    out.vWorld = q;\n    out.vFace = vec2(ab.x, 1.0 - ab.y);\n    out.vInfo = vec4(w.z";
/// `liveLit`'s march.
const LIVE_SUN: &str = "        sun = rcSun(p + n * LIVE_LIFT, c);\n";

/// The animal layers' pipeline statistics as the timed frames draw them: the body cubes', and
/// the fine models' with their LIVE faces' (layers A and B summed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FigureStats {
    pub coarse: PlantStats,
    pub fine: PlantStats,
}

/// The queries of [`FigureStats`]: one a layer (A, B) and kind (body cubes, fine).
pub(super) const STAT_QUERIES: u32 = 4;

/// The query of `layer_b`'s `fine` (or body-cube) draws.
pub(super) fn stat_query(layer_b: bool, fine: bool) -> u32 {
    2 * u32::from(layer_b) + u32::from(fine)
}

/// [`FigureStats`] from the queries' statistics (in [`stat_query`]'s order).
pub(super) fn figure_stats(q: &[PlantStats]) -> FigureStats {
    let sum = |a: PlantStats, b: PlantStats| PlantStats {
        vertices: a.vertices + b.vertices,
        primitives_in: a.primitives_in + b.primitives_in,
        primitives_out: a.primitives_out + b.primitives_out,
        fragments: a.fragments + b.fragments,
    };
    let at = |i: u32| q.get(i as usize).copied().unwrap_or_default();
    FigureStats {
        coarse: sum(at(stat_query(false, false)), at(stat_query(true, false))),
        fine: sum(at(stat_query(false, true)), at(stat_query(true, true))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources() -> [(&'static str, String); 3] {
        [
            ("figure", super::super::life::figure_source().unwrap()),
            ("fine", super::super::fine::fine_source().unwrap()),
            ("live", super::super::fine_live::live_draw_source().unwrap()),
        ]
    }

    fn edit(p: FigureWhy, which: &str, s: String) -> Result<String> {
        match which {
            "figure" => p.edit_figure(s),
            "fine" => p.edit_fine(s),
            _ => p.edit_live(s),
        }
    }

    fn edits(p: FigureWhy, which: &str) -> usize {
        match which {
            "figure" => p.figure_edits().len(),
            "fine" => p.fine_edits().len(),
            _ => p.live_edits().len(),
        }
    }

    #[test]
    fn no_value_is_off_and_every_name_reads_back() {
        assert_eq!(FigureWhy::default(), FigureWhy::Off);
        assert_eq!(FigureWhy::parse("").unwrap(), FigureWhy::Off);
        for p in FigureWhy::ALL {
            assert_eq!(FigureWhy::parse(p.name()).unwrap(), p);
        }
        assert!(FigureWhy::parse("no_drw").is_err());
    }

    /// Off: no source edit and every draw today's (the whole range once, every distance,
    /// every upload, both kinds).
    #[test]
    fn off_leaves_the_sources_and_the_draws_as_they_are() {
        for (which, s) in sources() {
            assert_eq!(edit(FigureWhy::Off, which, s.clone()).unwrap(), s, "{which}");
        }
        let p = FigureWhy::Off;
        assert!(p.draws_coarse() && p.draws_fine());
        assert!(p.draws_at(0.0) && p.draws_at(1.0e6));
        for n in [0, 1, 2, 7, 36] {
            assert_eq!(p.coarse_draws(5, n), [Some(5..5 + n), None]);
            assert_eq!(p.fine_faces(n), [Some(0..n), None]);
        }
        for _ in 0..3 {
            assert!(p.uploads_coarse() && p.uploads_fine());
        }
    }

    /// Each probe edits exactly the sources it names, every edit applies once, and every
    /// edited source is valid WGSL.
    #[test]
    fn every_probe_changes_what_it_names_and_its_sources_validate() {
        for p in FigureWhy::ALL {
            for (which, today) in sources() {
                let edited = edit(p, which, today.clone()).unwrap_or_else(|e| panic!("{p:?} {which}: {e}"));
                assert_eq!(edited != today, edits(p, which) > 0, "{p:?} {which}");
                let module = naga::front::wgsl::parse_str(&edited)
                    .unwrap_or_else(|e| panic!("{p:?} {which}: {}", e.emit_to_string(&edited)));
                naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                    .validate(&module)
                    .unwrap_or_else(|e| panic!("{p:?} {which}: {e:?}"));
            }
        }
        // The shader probes reach every animal source they claim.
        for p in [FigureWhy::Tiny, FigureWhy::NoSun, FigureWhy::SunDormant, FigureWhy::SunTwice, FigureWhy::FlatFrag] {
            assert!(["figure", "fine", "live"].iter().all(|w| edits(p, w) > 0), "{p:?}");
        }
        assert!(edits(FigureWhy::VertexTwice, "figure") > 0 && edits(FigureWhy::VertexTwice, "fine") > 0);
    }

    /// The draw probes' ranges: halves cover the draw exactly (split), the first half alone
    /// (half), and the kind and distance switches.
    #[test]
    fn the_draw_probes_halve_split_and_leave_out_what_they_name() {
        for n in [0u32, 1, 2, 3, 36, 37] {
            let h = n.div_ceil(2);
            assert_eq!(FigureWhy::Half.coarse_draws(10, n), [Some(10..10 + h), None]);
            let split = FigureWhy::SplitDraws.coarse_draws(10, n);
            let covered: Vec<u32> = split.iter().flatten().flat_map(|r| r.clone()).collect();
            assert_eq!(covered, (10..10 + n).collect::<Vec<_>>(), "split {n}");
            assert_eq!(split[1].is_some(), n >= 2);
            assert_eq!(FigureWhy::SplitDraws.fine_faces(n).iter().flatten().map(|r| r.len() as u32).sum::<u32>(), n);
        }
        assert!(!FigureWhy::NoDraw.draws_coarse() && !FigureWhy::NoDraw.draws_fine());
        assert!(!FigureWhy::NoCoarse.draws_coarse() && FigureWhy::NoCoarse.draws_fine());
        assert!(FigureWhy::NoFine.draws_coarse() && !FigureWhy::NoFine.draws_fine());
        assert!(FigureWhy::NearOnly.draws_at(NEAR_PX) && !FigureWhy::NearOnly.draws_at(0.99 * NEAR_PX));
        assert!(FigureWhy::StillUploads.uploads_coarse());
        assert!(!FigureWhy::StillUploads.uploads_coarse());
    }

    #[test]
    fn bands_split_at_their_edges() {
        assert_eq!(band(0.0), 0);
        assert_eq!(band(0.49), 0);
        assert_eq!(band(0.5), 1);
        assert_eq!(band(3.9), 3);
        assert_eq!(band(4.0), 4);
        assert_eq!(band(f32::INFINITY), 4);
    }

    /// The animal counter slots are the ones Rust reads and fit between the plant ranges.
    #[test]
    fn the_animal_counter_slots_are_the_ones_read_and_past_the_plants() {
        let fig = include_str!("../../../shaders/rcore_figure.wgsl");
        let first = super::super::life::FIGURE_FRAGS_SLOT;
        for (i, name) in ["FIG_N_FRAGS", "FIG_N_SUNS", "FIG_N_CUBE_SUNS"].iter().enumerate() {
            assert!(fig.contains(&format!("const {name} = {}u;", first + i)), "{name} at slot {}", first + i);
        }
        assert!(first > super::super::life::PLANT_VERTICES_SLOT);
        let census = super::super::life::PLANT_CELL_CENSUS_SLOT;
        let plant = include_str!("../../../shaders/rcore_plant.wgsl");
        assert!(plant.contains(&format!("plantTally({census}u + censusBin(i)")));
        assert!(first + 2 < census);
        assert!(first + 2 < crate::wgpu_backend::work_count::WorkCounter::SLOTS);
    }
}

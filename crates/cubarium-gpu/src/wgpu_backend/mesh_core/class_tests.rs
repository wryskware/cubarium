//! RENDER-TESTS-A: independent CPU checks of MESH-GLYPHS' classing and remesh law, RTX-APP's
//! stop faces, and the mesh primary's shared uniform blocks.
//!
//! Oracles: a brute-force enumeration of a solid's exposed stopper sides (each unit face of a
//! sun-stopping cell whose neighbour does not stop the sun); the chunk-border rule worked from
//! the cell coordinates alone (own chunk, and the chunk across each chunk face the cell lies
//! on, x round the ring); the classes as the module documents them (terrain: material bits;
//! stamped: a block part or a sprout; stopper: a block part), written out here rather than
//! taken from `class_of`; and naga's layout of the WGSL structs. Inputs come from a fixed LCG,
//! small enough to run in milliseconds.
#![forbid(unsafe_code)]

use super::mesher::{CHUNK, NORMALS, STOP, Solid, mesh_chunk, stop_faces};

/// A fixed LCG (Numerical Recipes), so a failure replays from the printed trial number.
struct Lcg(u32);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 >> 8
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

// The voxel texel's part numbers (`crate::voxel::PART_*`).
const TRUNK: u8 = 1;
const CROWN: u8 = 2;
const HEART: u8 = 3;
const SPROUT: u8 = 4;
const INTERIM: u8 = 5;
const LOG: u8 = 6;
const MARK: u8 = 7;

fn texel(material: u8, part: u8) -> [u8; 4] {
    [material | (part << 2), 0, 0, 0]
}

/// The class of a texel as `mesher`'s module doc and `rcore.wgsl`'s `drawnCell` say, worked
/// here: terrain where the material bits are set; else stamped where the part is a block part
/// or a sprout; a stopper where it is a block part (log, trunk, crown, heart, interim animal).
fn my_class(t: [u8; 4]) -> (bool, bool, bool) {
    let (m, part) = (t[0] & 3, (t[0] >> 2) & 7);
    if m != 0 {
        return (true, false, false);
    }
    let stop = matches!(part, TRUNK | CROWN | HEART | INTERIM | LOG);
    (false, stop || part == SPROUT, stop)
}

/// The chunks a changed cell's faces can lie in, by the chunk-border rule: its own, and the
/// chunk across each chunk face it lies on (x round the ring; y and z only inside the world).
fn border_chunks(dims: [u32; 3], c: [u32; 3]) -> Vec<[u32; 3]> {
    let own = c.map(|v| v / CHUNK);
    let mut out = vec![own];
    for a in 0..3 {
        // The cell on each side of this one along axis a, round the ring in x.
        let lo = if c[a] == 0 { (a == 0).then(|| dims[0] - 1) } else { Some(c[a] - 1) };
        let hi = if c[a] + 1 == dims[a] { (a == 0).then_some(0) } else { Some(c[a] + 1) };
        for nb in [lo, hi].into_iter().flatten() {
            let mut other = own;
            other[a] = nb / CHUNK;
            if other[a] != own[a] {
                out.push(other);
            }
        }
    }
    out
}

/// `Solid::reload` over boxes names exactly the chunks of the changed cells and the chunks
/// across the borders they lie on (sorted, once each), however the edits fall: on chunk
/// borders, across the ring's seam (the boxes wrap there), in a partial last chunk, and edits
/// that change a cell's part but not its class name nothing. Every chunk whose mesh changed is
/// among them, and the reloaded classes equal a fresh class of the new cells. Rejects a reload
/// that names only the own chunk, forgets the wrap of a box past the seam, names chunks for a
/// same-class part change, or names neighbours of cells off the chunk borders.
#[test]
fn a_reload_names_exactly_the_changed_cells_chunks_and_those_across_their_borders() {
    // 40 wide (a half chunk at the ring's end), 20 tall (a short second level of chunks),
    // 33 deep (a one-cell third level).
    let dims = [40u32, 20, 33];
    let idx = |x: u32, y: u32, z: u32| ((z * dims[1] + y) * dims[0] + x) as usize;
    let mut base = vec![[0u8; 4]; (dims[0] * dims[1] * dims[2]) as usize];
    for z in 0..dims[2] {
        for x in 0..dims[0] {
            base[idx(x, 0, z)] = texel(1, 0);
            base[idx(x, 1, z)] = texel(3, 0);
        }
    }
    let parts = [0, TRUNK, CROWN, HEART, SPROUT, INTERIM, LOG, MARK];
    let mut rng = Lcg(0x5EED_A11E);
    // Coordinates near the interesting places more often than not.
    let near = |rng: &mut Lcg, n: u32| -> u32 {
        let spots = [0, 1, 15, 16, 17, 31, 32, n - 1, n - 2];
        if rng.below(3) == 0 { rng.below(n) } else { spots[rng.below(spots.len() as u32) as usize].min(n - 1) }
    };
    let mut named_any = 0;
    for trial in 0..60 {
        let mut cells = base.clone();
        // Some stamped cells already there.
        for _ in 0..12 {
            let (x, y, z) = (rng.below(dims[0]), 2 + rng.below(6), rng.below(dims[2]));
            cells[idx(x, y, z)] = texel(0, parts[1 + rng.below(6) as usize]);
        }
        let mut s = Solid::from_cells(dims, &cells);
        let before: Vec<_> = all_chunks(dims).map(|at| mesh_chunk(&s, at)).collect();
        // Edits inside boxes (x may run past the seam), and a box with no edit in it.
        let mut boxes = Vec::new();
        let mut new = cells.clone();
        for _ in 0..1 + rng.below(4) {
            let o = [near(&mut rng, dims[0]), near(&mut rng, dims[1]), near(&mut rng, dims[2])];
            let e = [1 + rng.below(3), 1 + rng.below(3), 1 + rng.below(3)];
            let e = [e[0], e[1].min(dims[1] - o[1]), e[2].min(dims[2] - o[2])];
            for _ in 0..1 + rng.below(3) {
                let (x, y, z) = ((o[0] + rng.below(e[0])) % dims[0], o[1] + rng.below(e[1]), o[2] + rng.below(e[2]));
                let t = match rng.below(4) {
                    0 => texel(1 + rng.below(3) as u8, 0),
                    _ => texel(0, parts[rng.below(parts.len() as u32) as usize]),
                };
                new[idx(x, y, z)] = t;
            }
            boxes.push((o, e));
        }
        boxes.push(([near(&mut rng, dims[0]), 10, 20], [2, 2, 2]));
        let named = s.reload(&new, Some(&boxes));

        let mut want = std::collections::BTreeSet::new();
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                for x in 0..dims[0] {
                    if my_class(cells[idx(x, y, z)]) != my_class(new[idx(x, y, z)]) {
                        want.extend(border_chunks(dims, [x, y, z]));
                    }
                }
            }
        }
        let want: Vec<[u32; 3]> = want.into_iter().collect();
        let mut got = named.clone();
        got.sort();
        got.dedup();
        assert_eq!(named.len(), got.len(), "trial {trial}: a chunk named twice: {named:?}");
        assert_eq!(got, want, "trial {trial}: boxes {boxes:?}");
        assert!(s == Solid::from_cells(dims, &new), "trial {trial}: the reloaded classes are not a fresh class of the cells");
        for (at, b) in all_chunks(dims).zip(&before) {
            if mesh_chunk(&s, at) != *b {
                assert!(named.contains(&at), "trial {trial}: chunk {at:?}'s mesh changed but it was not named");
            }
        }
        named_any += usize::from(!named.is_empty());
    }
    assert!(named_any >= 30, "only {named_any} of 60 trials changed a class: the edits are too tame");
}

fn all_chunks(dims: [u32; 3]) -> impl Iterator<Item = [u32; 3]> {
    let n = dims.map(|v| v.div_ceil(CHUNK));
    (0..n[2]).flat_map(move |z| (0..n[1]).flat_map(move |y| (0..n[0]).map(move |x| [x, y, z])))
}

/// The unit faces a chunk's stop geometry covers: each quad's corners (integer, axis-aligned)
/// cut into unit squares, each named by the cell behind it (the square's centre less half the
/// outward normal the winding gives) and the normal's face index.
fn unit_faces(positions: &[[f32; 3]]) -> Vec<([i32; 3], usize)> {
    let mut out = Vec::new();
    for q in positions.chunks_exact(4) {
        let e1 = [q[1][0] - q[0][0], q[1][1] - q[0][1], q[1][2] - q[0][2]];
        let e2 = [q[3][0] - q[0][0], q[3][1] - q[0][1], q[3][2] - q[0][2]];
        let c = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let a = (0..3).max_by(|&i, &j| c[i].abs().total_cmp(&c[j].abs())).unwrap();
        let n = [0, 1, 2].map(|i| if i == a { c[a].signum() as i32 } else { 0 });
        assert!(c.iter().enumerate().all(|(i, v)| i == a || *v == 0.0), "a quad not square to an axis: {q:?}");
        let k = NORMALS.iter().position(|m| *m == n).unwrap();
        let lo = [0, 1, 2].map(|i| q.iter().map(|p| p[i]).fold(f32::INFINITY, f32::min) as i32);
        let hi = [0, 1, 2].map(|i| q.iter().map(|p| p[i]).fold(f32::NEG_INFINITY, f32::max) as i32);
        let (ua, va) = ((a + 1) % 3, (a + 2) % 3);
        for u in lo[ua]..hi[ua] {
            for v in lo[va]..hi[va] {
                let mut cell = [0i32; 3];
                cell[ua] = u;
                cell[va] = v;
                // The plane sits on the cell's +a side when the normal is +a.
                cell[a] = if n[a] > 0 { lo[a] - 1 } else { lo[a] };
                out.push((cell, k));
            }
        }
    }
    out
}

/// A chunk's stop faces are exactly the sides of its sun stoppers that meet a cell that does
/// not stop the sun (air, terrain, a sprout, a stopper's neighbour outside the world, across a
/// chunk border or round the ring's seam), each once, facing out: over random solids of
/// stoppers, sprouts and terrain straddling a chunk border and the seam. Rejects a face left
/// between two stoppers (in one chunk or across a border), a side toward terrain or a sprout
/// left out, a face given twice, a face wound inward, and a chunk facing another chunk's cells.
#[test]
fn stop_faces_are_exactly_the_stoppers_sides_that_meet_no_stopper() {
    let dims = [40u32, 20, 20];
    let mut rng = Lcg(0xFACE_0FF5);
    for trial in 0..40 {
        let mut s = Solid::new(dims);
        let mut classes = std::collections::HashMap::new();
        for _ in 0..60 {
            // Clustered round x 14..18 (a chunk border), x 37..42 (the seam), y 13..18.
            let x = match rng.below(3) {
                0 => 14 + rng.below(5),
                1 => (37 + rng.below(6)) % dims[0],
                _ => rng.below(dims[0]),
            };
            let (y, z) = (13 + rng.below(6), 14 + rng.below(4));
            let class = match rng.below(5) {
                0 => super::mesher::TERRAIN,
                1 => super::mesher::GLYPH,
                _ => super::mesher::GLYPH | STOP,
            };
            s.set_class(x, y, z, class);
            classes.insert([x, y, z], class);
        }
        let stops = |c: [i32; 3]| -> bool {
            if c[1] < 0 || c[1] >= dims[1] as i32 || c[2] < 0 || c[2] >= dims[2] as i32 {
                return false;
            }
            let x = c[0].rem_euclid(dims[0] as i32) as u32;
            classes.get(&[x, c[1] as u32, c[2] as u32]).is_some_and(|k| k & STOP != 0)
        };
        let mut faced = 0;
        for at in all_chunks(dims) {
            let m = mesh_chunk(&s, at);
            let mut got = unit_faces(&stop_faces(&s, at, &m.stop_cells));
            got.sort();
            let n = got.len();
            got.dedup();
            assert_eq!(got.len(), n, "trial {trial}, chunk {at:?}: a face given twice");
            let mut want = Vec::new();
            for (&c, &k) in &classes {
                if k & STOP == 0 || c.map(|v| v / CHUNK) != at {
                    continue;
                }
                let ci = c.map(|v| v as i32);
                for (f, nrm) in NORMALS.iter().enumerate() {
                    if !stops([ci[0] + nrm[0], ci[1] + nrm[1], ci[2] + nrm[2]]) {
                        want.push((ci, f));
                    }
                }
            }
            want.sort();
            assert_eq!(got, want, "trial {trial}, chunk {at:?}: stop faces (cell, face) differ from the stoppers' open sides");
            faced += n;
        }
        assert!(faced > 0, "trial {trial}: no stopper faced: the fixture is idle");
    }
}

// --- the shared uniform blocks ---------------------------------------------------------------

fn struct_size(source: &str, name: &str) -> u32 {
    let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    let mut layouter = naga::proc::Layouter::default();
    layouter.update(module.to_ctx()).unwrap();
    let (ty, _) = module.types.iter().find(|(_, t)| t.name.as_deref() == Some(name)).unwrap_or_else(|| panic!("no struct {name}"));
    layouter[ty].size
}

/// The size of the type of the module's global `name` (an immediate block may be a bare vector).
fn global_size(source: &str, name: &str) -> u32 {
    let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    let mut layouter = naga::proc::Layouter::default();
    layouter.update(module.to_ctx()).unwrap();
    let (_, g) = module.global_variables.iter().find(|(_, g)| g.name.as_deref() == Some(name)).unwrap_or_else(|| panic!("no global {name}"));
    layouter[g.ty].size
}

/// As `core_cam_matches_the_shader` for the core's camera: the mesh raster's camera buffer is
/// `RASTER_CAM_BYTES`, which must be the raster's `RasterCam` in both of its modules (the
/// terrain's and the stamped cells', composed after the core's library); a lap's block fits its
/// dynamic-offset stride; the extra pass's immediate block (`msCap`, set by the march's and the
/// hardware sun's extra pipelines alike) is `CAP_IMMEDIATES`. A field added to one of these
/// must grow its size, or the bind or the immediate write fails at draw time.
#[test]
fn the_mesh_primarys_shared_blocks_match_the_shaders() {
    let core = super::super::render_core::source().unwrap();
    let glyph = super::glyph_raster_source(&core);
    for (what, source) in [("terrain raster", super::terrain_raster_source().to_string()), ("stamped raster", glyph)] {
        assert_eq!(u64::from(struct_size(&source, "RasterCam")), super::RASTER_CAM_BYTES, "{what}: RasterCam");
        assert!(u64::from(struct_size(&source, "Lap")) <= super::LAP_STRIDE, "{what}: Lap outgrows its stride");
    }
    assert!(u64::from(struct_size(super::water::RASTER, "Lap")) <= super::LAP_STRIDE, "water raster: Lap outgrows its stride");
    let shade = format!("{core}\n{}\n{}", super::SHADE, super::water::WATER);
    assert_eq!(global_size(&shade, "msCap"), super::CAP_IMMEDIATES, "the extra pass's immediates");
    #[cfg(feature = "rtx")]
    for ms in [false, true] {
        let rtx = super::rtx::source(ms).unwrap();
        assert_eq!(global_size(&rtx, "msCap"), super::CAP_IMMEDIATES, "the hardware sun's extra pass's immediates (ms {ms})");
    }
}

// --- WATER-FAR-2-TESTS: the mesh's floor room -----------------------------------------------------

/// **The floors buffer holds a 16-byte head and a 16-byte entry for every sample of every pixel,
/// within the binding limit it is given.** Worked by hand from WATER-FAR-2's own numbers (133 MB
/// at 1080p on 4 samples): room for every pixel when the limit allows it; past the limit, no
/// more than the limit and whole entries only (the shader's array of vec4<u32> past the head),
/// a limit one byte short of the whole leaving one sample's entry fewer; a tiny picture gets
/// room for sixteen pixels (never a zero-sized binding). At wgpu's default binding limit (128
/// MiB, the app device's) a 4K picture on 4 samples is capped to about a quarter of its pixels.
/// Rejects room for a quarter of the pixels (WATER-FAR's), a buffer past the limit, a part entry.
#[test]
fn floor_bytes_room_for_every_pixel_within_the_binding_limit() {
    use super::floor_bytes;
    let hd = 1920u64 * 1080;
    assert_eq!(floor_bytes(hd, 4, u64::MAX), 16 + 16 * 4 * hd);
    assert_eq!(floor_bytes(hd, 4, u64::MAX), 132_710_416, "1080p on 4 samples");
    assert_eq!(floor_bytes(hd, 1, u64::MAX), 16 + 16 * hd);
    let whole = 16 + 16 * 4 * hd;
    assert_eq!(floor_bytes(hd, 4, whole), whole, "a limit exactly the whole");
    assert_eq!(floor_bytes(hd, 4, whole - 1), whole - 16, "a byte short: one sample's entry fewer");
    for limit in [1u64 << 20, (1 << 20) + 7, 100_000_007] {
        let b = floor_bytes(hd, 4, limit);
        assert!(b <= limit && b % 16 == 0 && b > limit - 16, "limit {limit}: {b} bytes");
    }
    assert_eq!(floor_bytes(0, 4, u64::MAX), 16 + 16 * 4 * 16, "an empty picture: room for sixteen pixels");
    assert_eq!(floor_bytes(5, 4, u64::MAX), 16 + 16 * 4 * 16);
    let uhd = 3840u64 * 2160;
    let capped = floor_bytes(uhd, 4, 128 << 20);
    assert_eq!(capped, 128 << 20, "4K on 4 samples at the default binding limit is capped");
    assert!((capped - 16) / 16 < 4 * uhd / 3, "4K: room for {} of {} samples", (capped - 16) / 16, 4 * uhd);
}

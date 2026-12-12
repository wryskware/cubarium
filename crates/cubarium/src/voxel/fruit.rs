//! **BLOOMCROWN-FRUIT look**: the bloomcrown's one big fruit on its model (Wrysk,
//! 2026-10-22, take 1 "the swelling heart": "yeah 1 is most like what i imagined"; the look
//! "sheet looks good. pointed plates", `art/gen/artbook/bloomcrown-fruit-swelling.png` and
//! `-ripe.png`; `design/7_Research/bloomcrown-fruit-2026-10-22/pitch.md` §4.1).
//!
//! The crown's core becomes a dense plated fruit rising out of the vane ring; the vanes
//! fold back into a collar under it as it grows; ripe, the plates part along their seams.
//! Read-only from the stand's crop ([`Stand::crop_look`]):
//!
//! - **Bare, Flower** draw the model as it is: today's crown, its pod (the core) and, while
//!   the flowers hold nectar, its bloom.
//! - **Swelling, Ripe** draw [`dress`]: the fruit in place of the pod, its size following
//!   the fruit hanging (`fill`), and the crown **giving way** to it (Wrysk, 2026-10-23:
//!   "itd basically work and read better if some of the bloomcrown petals shrank or fell
//!   off"): the petals above the pod shrink down into a small collar under the fruit, and
//!   the outer ones, outside the fruit's widest, fall off one by one. Given way in full by
//!   half the set ([`GIVE_BY`]), so a swelling fruit is plainly seen; ripe, it stands clear.
//! - **Spent** draws the crown growing back over the rest (`CropLook::rest`, the rest still to
//!   go): the fallen petals return and the shrunk ones rise, in the reverse order, until the
//!   rest ends on today's full crown. So the one Bare tick between a rest and the next
//!   flowering draws what the rest's end drew, and nothing blinks.
//!
//! Each fruit cell is a **plate** ([`Tag::Fruit`]); neighbouring plates alternate between
//! two styles of the same colour, so the renderer draws the seam between them as it draws a
//! crown's edge. Ripe, each plate's seam row glows warm (the crown lip's emitting rows,
//! `colours::plant_emission`).
//!
//! Nothing here moves on its own clock: the renderer fades every change. A plate or petal
//! arriving or leaving grows in or shrinks out where it is (the plant pass, `[plants] grow_s`), a style swap
//! cross-fades (`[light] colour_fade_s`), a glow ramps (`[light] emit_fade_s`).

use cubarium_voxel_flora::{CropStage, Species, SpeciesConfig, Stand};

use super::model::{self, ModelCell, Tag};

/// The full fruit's width and height, metres, on an adult crown: his picks' fruit is about
/// as wide as the vane ring inside the collar and a third taller than wide (at 125 mm
/// voxels 3 plates across, 4 high). A pineapple (the pitch's scale) would be 1 × 2 voxels
/// and read as no plated mass.
pub const FRUIT_WIDTH_M: f64 = 0.4;
pub const FRUIT_HEIGHT_M: f64 = 0.5;
/// Where up the fruit it is widest (0 base, 1 tip): the picks' swell sits low.
const WIDEST_AT: f64 = 0.45;
/// How the fruit narrows above its widest to the pointed tip: `1 − t^TIP` of the widest.
const TIP: f64 = 2.0;
/// How far a petal above the pod shrinks down with the crown given way in full: its height
/// over the pod times `1 − FOLD`, so 1 brings every petal down to the pod's row, the collar.
const FOLD: f64 = 1.0;
/// The share of its own set a swelling fruit has made when the crown has given way in full
/// (it gives way in step with the fruit until then).
const GIVE_BY: f64 = 0.5;
/// The hash layer that orders the outer petals' fall ([`model::keep_threshold`]), apart from
/// every foliage index, `FRUIT_LAYER` and `FADE_LAYER`.
const FALL_LAYER: u8 = 0xfd;
/// The quanta size and fold are drawn in (a restamp per quantum, not per tick).
const QUANTA: f64 = 64.0;
/// The smallest plant (crown radius over the adult's) the fruit scales down with.
const SMALLEST: f64 = 0.5;

/// Whether a species draws its crop as a fruit on its model.
pub fn draws(species: Species) -> bool {
    species == Species::Bloomcrown
}

/// **What a fruiting (or resting) stand draws**, quantised so a stamp holds while it holds:
/// whether a fruit hangs, its size (the cube root of `fill`, so its volume follows the fruit
/// hanging), how far the crown has given way (`fold`), whether it is ripe, and the plant's
/// scale (its crown radius over the adult's, at least [`SMALLEST`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FruitDraw {
    fruit: bool,
    size: u8,
    fold: u8,
    scale: u8,
    pub ripe: bool,
}

fn clamp_scale(scale: f64) -> f64 {
    if scale.is_finite() { scale.clamp(SMALLEST, 1.0) } else { 1.0 }
}

fn quantum(x: f64) -> u8 {
    (x.clamp(0.0, 1.0) * QUANTA).round() as u8
}

impl FruitDraw {
    /// From the crop's stage and fill and the plant's scale, for a full set; `None` for a
    /// stage drawn as the model is (Bare, Flower, and Spent without its rest:
    /// [`FruitDraw::spent`]).
    pub fn new(stage: CropStage, fill: f64, scale: f64) -> Option<FruitDraw> {
        FruitDraw::with_set(stage, fill, 1.0, scale)
    }

    /// The same for a set of `set` (a share of the cap, where `fill` is heading): a swelling
    /// fruit's crown gives way in step with `fill ÷ set` and in full by [`GIVE_BY`] of it;
    /// a ripe fruit's has given way in full.
    pub fn with_set(stage: CropStage, fill: f64, set: f64, scale: f64) -> Option<FruitDraw> {
        let fill = if fill.is_finite() { fill.clamp(0.0, 1.0) } else { 0.0 };
        let (ripe, give) = match stage {
            CropStage::Swelling => {
                let set = if set.is_finite() && set > 0.0 { set.min(1.0) } else { 1.0 };
                (false, fill / (GIVE_BY * set))
            }
            CropStage::Ripe => (true, 1.0),
            CropStage::Bare | CropStage::Flower | CropStage::Spent => return None,
        };
        Some(FruitDraw {
            fruit: true,
            size: quantum(fill.cbrt()),
            fold: quantum(give),
            scale: quantum(clamp_scale(scale)),
            ripe,
        })
    }

    /// A spent stand's crown growing back: given way by `rest` (the rest still to go over
    /// the mean rest, `CropLook::rest`), no fruit. `None` once that rounds to nothing, so
    /// the rest ends on the model as it is.
    pub fn spent(rest: f64, scale: f64) -> Option<FruitDraw> {
        let fold = quantum(if rest.is_finite() { rest } else { 0.0 });
        (fold > 0).then(|| FruitDraw {
            fruit: false,
            size: 0,
            fold,
            scale: quantum(clamp_scale(scale)),
            ripe: false,
        })
    }

    /// What `stand` draws, or `None` (a species without a fruit look, or nothing to dress
    /// now).
    pub fn of(stand: &Stand, sc: &SpeciesConfig) -> Option<FruitDraw> {
        if !draws(stand.species) || !(sc.fruit_cap > 0.0) {
            return None;
        }
        let look = stand.crop_look(sc);
        let full = sc.crown_radius_m_at(sc.wood_max);
        let scale = if full > 0.0 { sc.crown_radius_m_at(stand.wood) / full } else { 1.0 };
        match look.stage {
            CropStage::Spent => FruitDraw::spent(look.rest, scale),
            stage => FruitDraw::with_set(stage, look.fill, look.set, scale),
        }
    }

    /// Whether a fruit hangs (Swelling, Ripe) rather than a crown growing back (Spent).
    pub fn has_fruit(self) -> bool {
        self.fruit
    }

    /// The fruit's drawn size, `0..=1` of the full fruit's (linear).
    pub fn size(self) -> f64 {
        f64::from(self.size) / QUANTA
    }

    /// How far the crown has given way, `0..=1`: its petals' shrink, and the share of the
    /// outer ones fallen.
    pub fn fold(self) -> f64 {
        f64::from(self.fold) / QUANTA
    }

    fn scale(self) -> f64 {
        f64::from(self.scale) / QUANTA
    }
}

/// A model dressed with its fruit: the cells, and the fruit's base and full top (model
/// offsets) for its colour ramp.
#[derive(Clone, Debug, PartialEq)]
pub struct Dressed {
    pub cells: Vec<ModelCell>,
    pub base: i32,
    pub top: i32,
}

/// The full fruit's shape about its own axis, in voxels: base plane `base_y` (the pod's
/// bottom face), radius `r` at its widest, height `h`.
#[derive(Clone, Copy, Debug)]
struct Shape {
    base_y: f64,
    r: f64,
    h: f64,
}

impl Shape {
    /// The fruit's radius at height `u` (0 base, 1 tip) over its widest: an ellipse's quarter
    /// below the widest, a pointed taper above. Concave, so the shape is convex.
    fn profile(u: f64) -> f64 {
        if !(0.0..=1.0).contains(&u) {
            return 0.0;
        }
        if u <= WIDEST_AT {
            let t = (WIDEST_AT - u) / WIDEST_AT;
            (1.0 - t * t).max(0.0).sqrt()
        } else {
            let t = (u - WIDEST_AT) / (1.0 - WIDEST_AT);
            (1.0 - t.powf(TIP)).max(0.0)
        }
    }

    fn radius_squared(&self, y: f64) -> f64 {
        let u = (y - self.base_y) / self.h;
        let r = self.r * Shape::profile(u);
        r * r
    }
}

/// The pod's offset height: the cell on the axis just above the trunk's top (the crown's
/// core), or the lowest axis cell when the model has no trunk there. The axis is the root's
/// world voxel column (`per` model cells across: 1 a coarse model, 16 a fine one at 125 mm / 16).
fn pod_y(cells: &[ModelCell], per: i32) -> i32 {
    let axis = || cells.iter().filter(|m| m.offset[0].div_euclid(per) == 0 && m.offset[2].div_euclid(per) == 0);
    match axis().filter(|m| m.tag == Tag::Trunk).map(|m| m.offset[1]).max() {
        Some(top) => top + 1,
        None => axis().map(|m| m.offset[1]).min().unwrap_or(0),
    }
}

/// **The model dressed with its fruit**: `cells` (one state of the crown, or a cross-fade
/// between two) with
///
/// - the fruit's plates: cells inside the fruit scaled about the pod by `draw.size()`.
///   A fruit just set draws only the pod. Growing only adds plates; shrinking (eaten)
///   takes the outermost first;
/// - the crown giving way by `draw.fold()`: each foliage cell above the pod (a petal)
///   shrunk down, its height over the pod times `1 − FOLD · fold`, rounded half up, so the
///   petals come down into a small collar under the fruit; and each such petal outside the
///   full fruit's widest radius fallen once `fold` passes its own threshold (a hash of its
///   offset, so they go one by one, and a petal fallen at one fold is fallen at every
///   larger one). The rows at and below the pod (the collar) and the trunk stay;
/// - every model cell a plate sits on dropped (the fruit takes the pod and the bloom), and a
///   folded cell that lands on a plate or on another cell dropped.
///
/// Without a fruit (`draw` from [`FruitDraw::spent`]) only the crown gives way: the pod and
/// bloom stay.
///
/// Plates alternate two materials (0 and 1) by the parity of their offset, which a quarter
/// turn keeps; the colours ignore it. Offsets are unturned, as the model's are.
pub fn dress(cells: &[ModelCell], draw: FruitDraw, voxel_m: f64) -> Dressed {
    dress_at(cells, draw, voxel_m, 1)
}

/// **FINE-PLANTS-3: [`dress`] for a fine model**, `per` of its cells along a world voxel's
/// edge (its offsets from the root world voxel's corner, the axis through that voxel's middle).
/// The fruit's size is in metres, so the same; it stands on the axis over the fine stem's top
/// (the coarse rule found no trunk on the cell column at offset 0, so put the fruit on the
/// ground and folded the whole crown down to it). A petal falls with its world voxel (the
/// coarse petal it is part of: [`model::keep_threshold`] of that voxel), so the fine petals of
/// one coarse petal go together. Each plate is a world voxel of the fruit, as a coarse plate;
/// the fine cells along a plate's low faces are its **seam** (material 1, the rest 0), which
/// the fine palette paints the seam colour and lights ripe (the coarse glyph's marked rows).
pub fn dress_fine(cells: &[ModelCell], draw: FruitDraw, voxel_m: f64, per: u16) -> Dressed {
    dress_at(cells, draw, voxel_m, i32::from(per.max(1)))
}

fn dress_at(cells: &[ModelCell], draw: FruitDraw, voxel_m: f64, per: i32) -> Dressed {
    let vm = if voxel_m > 0.0 { voxel_m } else { 0.125 };
    let pod = pod_y(cells, per);
    // The axis in cell-middle coordinates: 0 on a coarse model, 7.5 on a fine one of 16.
    let c = f64::from(per - 1) * 0.5;
    let k = draw.scale();
    let shape = Shape {
        base_y: f64::from(pod) - 0.5,
        r: 0.5 * FRUIT_WIDTH_M * k / vm,
        h: FRUIT_HEIGHT_M * k / vm,
    };
    let rows = shape.h.ceil().max(1.0) as i32;
    let mut out: Vec<ModelCell> = Vec::new();
    if draw.fruit {
        let mut plate = |dx: i32, dy: i32, dz: i32| {
            let material = if per == 1 {
                (dx + dy + dz).rem_euclid(2) as u8
            } else {
                u8::from(dx.rem_euclid(per) == 0 || dz.rem_euclid(per) == 0 || (dy - pod).rem_euclid(per) == 0)
            };
            out.push(ModelCell { offset: [dx, dy, dz], material, tag: Tag::Fruit });
        };
        // The convex fruit grows about the pod. The old 20 bisections rounded each
        // cell's first visible size up, so test once at the size rounded down instead.
        const STEPS: f64 = (1 << 20) as f64;
        let size = (draw.size() * STEPS).floor() / STEPS;
        if size == 0.0 {
            // Only the anchor itself, which lies between cells on an even grid.
            if per % 2 == 1 {
                plate(c as i32, pod, c as i32);
            }
        } else {
            let (lo, hi) = ((c - shape.r).floor() as i32, (c + shape.r).ceil() as i32);
            for dy in pod..pod + rows {
                // Keep the full height: a zero-radius row still includes the axis.
                let y = f64::from(pod) + f64::from(dy - pod) / size;
                let r2 = shape.radius_squared(y);
                for dz in lo..=hi {
                    let z = (f64::from(dz) - c) / size;
                    let z2 = z * z;
                    if z2 > r2 {
                        continue;
                    }
                    for dx in lo..=hi {
                        let x = (f64::from(dx) - c) / size;
                        if x * x + z2 <= r2 {
                            plate(dx, dy, dz);
                        }
                    }
                }
            }
        }
    }
    let mut taken: rustc_hash::FxHashSet<[i32; 3]> = out.iter().map(|m| m.offset).collect();
    let fold = draw.fold();
    let widest = shape.r * shape.r;
    for m in cells {
        let mut offset = m.offset;
        if matches!(m.tag, Tag::Foliage(_)) && offset[1] > pod {
            let (x, z) = (f64::from(offset[0]) - c, f64::from(offset[2]) - c);
            let world = offset.map(|v| v.div_euclid(per));
            if x * x + z * z > widest && model::keep_threshold(0, world, FALL_LAYER) < fold {
                continue;
            }
            let h = f64::from(offset[1] - pod);
            offset[1] = pod + (h * (1.0 - FOLD * fold) + 0.5).floor() as i32;
        }
        if !taken.insert(offset) {
            continue;
        }
        out.push(ModelCell { offset, ..*m });
    }
    Dressed {
        cells: out,
        base: pod,
        top: pod + rows - 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(offset: [i32; 3], tag: Tag) -> ModelCell {
        ModelCell { offset, material: 3, tag }
    }

    /// A crown like the adult bloomcrown's at 125 mm: a stem to y 4, the pod at y 5, a vane
    /// ring at radius 1 on y 5 and 6, and the vane tips at radius 2 on y 7.
    fn crown() -> Vec<ModelCell> {
        let mut c: Vec<_> = (0..5).map(|y| cell([0, y, 0], Tag::Trunk)).collect();
        c.push(cell([0, 5, 0], Tag::Foliage(1)));
        c.push(cell([0, 6, 0], Tag::Accent));
        for y in 5..7 {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)] {
                c.push(cell([dx, y, dz], Tag::Foliage(1)));
            }
        }
        for (dx, dz) in [(2, 0), (-2, 0), (0, 2), (0, -2)] {
            c.push(cell([dx, 7, dz], Tag::Foliage(1)));
        }
        c
    }

    fn plates(d: &Dressed) -> Vec<[i32; 3]> {
        d.cells.iter().filter(|m| m.tag == Tag::Fruit).map(|m| m.offset).collect()
    }

    fn draw(stage: CropStage, fill: f64) -> FruitDraw {
        FruitDraw::new(stage, fill, 1.0).expect("a fruit stage")
    }

    #[test]
    fn only_swelling_and_ripe_draw_a_fruit() {
        for stage in [CropStage::Bare, CropStage::Flower, CropStage::Spent] {
            assert_eq!(FruitDraw::new(stage, 0.5, 1.0), None, "{stage:?}");
        }
        assert!(!draw(CropStage::Swelling, 0.5).ripe);
        assert!(draw(CropStage::Ripe, 0.5).ripe);
    }

    #[test]
    fn a_fruit_just_set_is_the_pod_alone() {
        let d = dress(&crown(), draw(CropStage::Swelling, 0.0), 0.125);
        assert_eq!(plates(&d), vec![[0, 5, 0]]);
    }

    #[test]
    fn a_plate_on_the_rim_appears_at_its_first_size_quantum() {
        // At 50 mm the adult radius is 4 cells, height 10. One row above the pod
        // at quarter size maps to (4 + 0.5) / 10, exactly the widest row.
        let at = |size: f64| plates(&dress(&crown(), draw(CropStage::Swelling, size.powi(3)), 0.05));
        assert!(!at(15.0 / 64.0).contains(&[1, 6, 0]));
        let quarter = at(0.25);
        assert!(quarter.contains(&[1, 6, 0]));
        assert!(!quarter.contains(&[1, 6, 1]));
        assert!(quarter.contains(&[0, 14, 0]), "the zero-radius rows still include the axis");
    }

    #[test]
    fn fine_plates_respect_the_axis_between_cells_and_keep_their_seams() {
        let set = draw(CropStage::Swelling, 0.0);
        assert!(plates(&dress_fine(&[], set, 0.125, 2)).is_empty());
        assert_eq!(plates(&dress_fine(&[], set, 0.125, 3)), vec![[1, 0, 1]]);

        // At half size the fruit reaches the four nearest centres (distance √0.5)
        // only on row 1. The two low faces are seams and the far corner is body.
        let d = dress_fine(&[], draw(CropStage::Swelling, 0.125), 0.125, 2);
        assert_eq!(plates(&d), vec![[0, 1, 0], [1, 1, 0], [0, 1, 1], [1, 1, 1]]);
        assert_eq!(d.cells.iter().map(|m| m.material).collect::<Vec<_>>(), [1, 1, 1, 0]);
    }

    #[test]
    fn a_growing_fruit_only_adds_plates_and_rises_above_the_pod() {
        let mut last: Vec<[i32; 3]> = Vec::new();
        for i in 0..=20 {
            let p = plates(&dress(&crown(), draw(CropStage::Swelling, f64::from(i) / 20.0), 0.125));
            assert!(last.iter().all(|c| p.contains(c)), "fill {}: a plate went", f64::from(i) / 20.0);
            assert!(p.iter().all(|c| c[1] >= 5), "nothing below the pod");
            last = p;
        }
        let full = last;
        assert!(full.iter().map(|c| c[1]).max().unwrap() >= 8, "the full fruit rises well above the pod");
        assert!(full.iter().any(|c| c[0].abs() == 1 && c[2].abs() == 1), "and is more than a column");
    }

    #[test]
    fn the_fruit_takes_the_pod_and_bloom_and_no_cell_is_drawn_twice() {
        let d = dress(&crown(), draw(CropStage::Ripe, 1.0), 0.125);
        for (i, a) in d.cells.iter().enumerate() {
            assert!(d.cells[i + 1..].iter().all(|b| b.offset != a.offset), "{:?} twice", a.offset);
        }
        assert!(!d.cells.iter().any(|m| m.tag == Tag::Accent), "the bloom is under the fruit");
        assert_eq!(d.cells.iter().filter(|m| m.tag == Tag::Trunk).count(), 5, "the stem is kept");
    }

    #[test]
    fn the_vane_tips_fold_down_as_the_fruit_fills() {
        let tips = |fill: f64| {
            let d = dress(&crown(), draw(CropStage::Swelling, fill), 0.125);
            d.cells.iter().filter(|m| m.tag != Tag::Fruit && m.offset[1] >= 7).count()
        };
        assert_eq!(tips(0.0), 4, "unfolded at the set");
        assert_eq!(tips(1.0), 0, "folded into the collar when full");
    }

    #[test]
    fn neighbouring_plates_alternate_style() {
        let d = dress(&crown(), draw(CropStage::Ripe, 1.0), 0.125);
        let p: Vec<_> = d.cells.iter().filter(|m| m.tag == Tag::Fruit).collect();
        for a in &p {
            for b in &p {
                let side = (a.offset[0] - b.offset[0]).abs() + (a.offset[2] - b.offset[2]).abs() == 1
                    && a.offset[1] == b.offset[1];
                if side {
                    assert_ne!(a.material, b.material, "{:?} {:?}", a.offset, b.offset);
                }
            }
        }
    }

    #[test]
    fn the_outer_petals_fall_and_the_rest_shrink_into_a_collar() {
        let above = |d: &Dressed| -> Vec<[i32; 3]> {
            d.cells.iter().filter(|m| matches!(m.tag, Tag::Foliage(_)) && m.offset[1] > 5).map(|m| m.offset).collect()
        };
        let ripe = dress(&crown(), draw(CropStage::Ripe, 1.0), 0.125);
        assert!(above(&ripe).is_empty(), "ripe stands clear: {:?}", above(&ripe));
        let collar = |d: &Dressed| d.cells.iter().filter(|m| matches!(m.tag, Tag::Foliage(_)) && m.offset[1] == 5).count();
        assert!(collar(&ripe) > 0, "a collar stays under the fruit");
        let set = dress(&crown(), draw(CropStage::Swelling, 0.0), 0.125);
        assert_eq!(above(&set).len(), 12, "the set keeps the whole crown");
        // A small set gives way by its own end, as a full one does.
        let small = FruitDraw::with_set(CropStage::Swelling, 0.1, 0.2, 1.0).unwrap();
        assert!(above(&dress(&crown(), small, 0.125)).is_empty());
    }

    #[test]
    fn a_spent_crown_grows_back_petal_by_petal_to_the_model() {
        assert_eq!(FruitDraw::spent(0.0, 1.0), None, "the rest ends on the model as it is");
        let mut last: Option<Vec<[i32; 3]>> = None;
        for i in (1..=32).rev() {
            let d = dress(&crown(), FruitDraw::spent(f64::from(i) / 32.0, 1.0).unwrap(), 0.125);
            assert!(d.cells.iter().all(|m| m.tag != Tag::Fruit), "no fruit while resting");
            assert!(d.cells.iter().any(|m| m.offset == [0, 5, 0]), "the pod is back");
            let tips: Vec<_> = d.cells.iter().filter(|m| m.offset[1] >= 7).map(|m| m.offset).collect();
            if let Some(l) = &last {
                assert!(l.iter().all(|c| tips.contains(c)), "rest {i}/32: a regrown tip went again");
            }
            last = Some(tips);
        }
    }

    /// FINE-PLANTS-3: a fine model's fruit stands on its axis over the stem, not on the ground.
    #[test]
    fn a_fine_models_fruit_stands_on_the_axis_over_the_stem() {
        let per = 16;
        let mut cells: Vec<ModelCell> = Vec::new();
        // A stem 8 fine cells across the root voxel's middle (4..12), 80 high; a crown over it.
        for y in 0..80 {
            for x in 4..12 {
                for z in 4..12 {
                    cells.push(cell([x, y, z], Tag::Trunk));
                }
            }
        }
        for y in 78..100 {
            for x in -8..24 {
                cells.push(cell([x, y, 7], Tag::Foliage(1)));
            }
        }
        let d = dress_fine(&cells, draw(CropStage::Ripe, 1.0), 0.125 / 16.0, per);
        let p = plates(&d);
        assert_eq!(d.base, 80, "the pod is the row over the stem's top");
        assert!(p.iter().all(|c| c[1] >= 80), "no plate below the pod");
        let (lo, hi) = (p.iter().map(|c| c[0]).min().unwrap(), p.iter().map(|c| c[0]).max().unwrap());
        assert_eq!(lo + hi, 15, "centred on the axis (7.5): {lo}..{hi}");
        assert!(hi - lo > 16, "about the coarse fruit's width: {lo}..{hi}");
        assert!(d.cells.iter().any(|m| m.tag == Tag::Fruit && m.material == 1), "plates have seams");
        assert!(d.cells.iter().any(|m| m.tag == Tag::Fruit && m.material == 0), "and bodies");
        assert_eq!(d.cells.iter().filter(|m| m.tag == Tag::Trunk).count(), 80 * 64, "the stem is kept");
    }
}

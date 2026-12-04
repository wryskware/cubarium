//! Three springturf specimens. The fan opens from a fold, the awn hangs from an
//! elbow, and a runner keeps its growing points apart even after grazing.
use super::{Cell, CoverLook, Env, FaceIn, Level, Neighbours, face_hash, unit};
use cubarium_voxel_flora::{Site, Species};

#[derive(Clone, Copy)]
enum Grass {
    Fan,
    Awn,
    Runner,
}

pub static LOOKS: &[&dyn CoverLook] = &[&Grass::Fan, &Grass::Awn, &Grass::Runner];

fn shade(rgb: u32, percent: u32) -> u32 {
    [16, 8, 0].into_iter().map(|s| ((((rgb >> s) & 255) * percent / 100).min(255)) << s).sum()
}

/// Draw in leaf coordinates: u along the leaf, v across it. The whole plant
/// turns together. Leave room for its ends and jitter the root across the leaf.
struct Leaf<'a> {
    out: &'a mut Vec<Cell>,
    turn: u64,
    row: i32,
    root: i32,
}

impl Leaf<'_> {
    fn put(&mut self, u: i32, y: i32, v: i32, rgb: u32) {
        let (a, b) = (self.root + u, self.row + v);
        let (x, z) = match self.turn % 4 {
            0 => (a, b),
            1 => (7 - b, a),
            2 => (7 - a, 7 - b),
            _ => (b, 7 - a),
        };
        self.out.push(Cell { at: [x, y, z], rgb });
    }
}

#[derive(Clone, Copy)]
struct Ink {
    base: u32,
    leaf: u32,
    accent: u32,
}

impl Ink {
    fn of(f: &FaceIn) -> Self {
        let c = f.colours;
        if f.cured {
            Self { base: shade(c.straw, 67), leaf: c.straw, accent: shade(c.straw, 112) }
        } else {
            Self { base: c.wood, leaf: c.crown, accent: c.heart }
        }
    }
}

/// The two sides part above a common basal fold. One stays in front of the other.
fn fan(p: &mut Leaf<'_>, ink: Ink, length: i32, full: bool, ripe: bool) {
    p.put(0, 0, 0, ink.base);
    if length <= 1 { return; }
    p.put(0, 1, 0, ink.base);
    let shoulder = length / 2;
    for y in 1..length {
        let u = if y <= shoulder { 1 } else { 2 };
        p.put(u, y, 0, ink.leaf);
        if y == shoulder && y + 1 < length { p.put(2, y, 0, ink.leaf); }
    }
    if length >= 4 {
        p.put(2, length - 2, 1, shade(ink.leaf, 76));
        p.put(2, length - 1, 1, if ripe { ink.accent } else { ink.leaf });
    }
    if full {
        for y in 0..(length - 2).max(1) {
            p.put(-1, y, 0, if y == 0 { ink.base } else { shade(ink.leaf, 82) });
        }
        if length >= 4 { p.put(-2, length - 3, 0, shade(ink.leaf, 82)); }
    }
}

/// A bent culm: the narrow end hangs one step below the elbow. A ripe grain
/// thickens the pendent side. Short culms keep a pointed, upright profile.
fn awn(p: &mut Leaf<'_>, ink: Ink, length: i32, ripe: bool) {
    let joint = length / 2;
    for y in 0..length {
        let u = i32::from(y > joint);
        let rgb = if y < 2 { ink.base } else { shade(ink.leaf, 76) };
        p.put(u, y, 0, rgb);
        if y == joint && y + 1 < length { p.put(1, y, 0, rgb); }
    }
    if length >= 4 {
        p.put(2, length - 1, 0, ink.leaf);
        p.put(3, length - 1, 0, ink.leaf);
        p.put(3, length - 2, 0, ink.leaf);
        if ripe { p.put(3, length - 2, 1, ink.accent); }
    }
}

/// A rooted parent and a younger shoot at the end of its ground-hugging runner.
/// The second shoot is one cell out of the first shoot's plane.
fn runner(p: &mut Leaf<'_>, ink: Ink, reach: i32, height: i32, ripe: bool) {
    // The runner takes a step across the leaf plane partway to the daughter.
    for u in -2..=0 { p.put(u, 0, 0, ink.base); }
    for u in 0..=reach { p.put(u, 0, 1, ink.base); }
    for y in 1..=height {
        p.put(-2, y, 0, if y == height { ink.leaf } else { shade(ink.leaf, 78) });
    }
    for y in 1..height { p.put(reach, y, 1, shade(ink.leaf, 85)); }
    if height >= 2 {
        p.put(-3, height, 0, if ripe { ink.accent } else { ink.leaf });
    }
}

impl CoverLook for Grass {
    fn name(&self) -> &'static str {
        match self { Self::Fan => "AG-1", Self::Awn => "AG-2", Self::Runner => "AG-3" }
    }
    fn title(&self) -> &'static str {
        match self { Self::Fan => "Folded fans", Self::Awn => "Hooked awns", Self::Runner => "Runner pairs" }
    }
    fn species(&self) -> &'static [Species] { &[Species::Springturf] }

    fn cells(&self, f: &FaceIn, nb: &Neighbours, level: Level, _: &Env<'_>, out: &mut Vec<Cell>) {
        if f.cover <= 0.0 || f.size <= 0.0 { return; }
        let h = face_hash(f.site, 93);
        // Close neighbours share some lean. Each root still has its own position.
        let family = Site { x: f.site.x / 3, y: f.site.y / 2, z: f.site.z / 3 };
        let family_hash = face_hash(family, 41);
        let habit = unit(family_hash);
        let turn = if h & 3 == 0 { h >> 8 } else { family_hash };
        // Curing can shed foliage down to the grazing floor. Its remaining
        // straw still has length; the dry coat follows that surviving stock.
        let vigour = if f.stripped && !f.cured {
            0.0
        } else {
            f.fill.sqrt() * (0.4 + 0.6 * f.size.sqrt())
        };
        let occupied = match self {
            Self::Fan => 0.57 + 0.28 * habit,
            Self::Awn => 0.39 + 0.34 * habit,
            Self::Runner => 0.50 + 0.32 * habit,
        };
        if unit(h) >= occupied * f.cover { return; }
        let ink = Ink::of(f);
        let ripe = f.parcel >= 1.0 && vigour > 0.0;
        let root = match self {
            Self::Fan => 2 + ((h >> 20) % 4) as i32,
            Self::Awn => ((h >> 20) % 5) as i32,
            Self::Runner => 3 + ((h >> 20) & 1) as i32,
        };
        let mut p = Leaf { out, turn, row: ((h >> 12) % 7) as i32, root };
        let individual = unit(face_hash(f.site, 171));
        let length = match self {
            Self::Fan => 1 + (vigour * (2.0 + 3.5 * individual)).round() as i32,
            Self::Awn => 1 + (vigour * (3.0 + 6.5 * individual)).round() as i32,
            Self::Runner => 1 + (vigour * (0.8 + 2.8 * individual)).round() as i32,
        };
        if level == Level::Mid {
            // Coarse marks leave ground between the plants. A basal stub or thin leaf
            // represents less projected area than a full plant.
            if unit(face_hash(f.site, 131)) >= 0.17 + 0.83 * vigour { return; }
            let rgb = match self {
                Self::Fan if vigour > 0.3 => ink.leaf,
                Self::Awn if length >= 5 => shade(ink.leaf, 86),
                Self::Runner if length >= 2 => shade(ink.leaf, 76),
                _ => ink.base,
            };
            p.out.push(Cell { at: [0, 0, 0], rgb });
            if matches!(self, Self::Awn) && length > 8 {
                // A grain covers a fraction of the crown in projection. Only an
                // occasional tall, ripe head carries that glint into a whole cell.
                let tip = if ripe && (h >> 36) & 7 == 0 { ink.accent } else { ink.leaf };
                p.out.push(Cell { at: [0, 1, 0], rgb: tip });
            }
            return;
        }
        match self {
            Self::Fan => fan(&mut p, ink, length, f.fill >= 0.35 && !f.stripped, ripe),
            Self::Awn => awn(&mut p, ink, length, ripe),
            Self::Runner => {
                let (dx, dz) = [(1, 0), (0, 1), (-1, 0), (0, -1)][(turn % 4) as usize];
                let linked = nb.cover[(1 + dz) as usize][(1 + dx) as usize] > 0.0
                    && nb.rise[(1 + dz) as usize][(1 + dx) as usize].abs_diff(0) <= 1;
                let reach = if linked && f.cover >= 0.5 { 1 + ((h >> 28) % 3) as i32 } else { 0 };
                runner(&mut p, ink, reach, length - 1, ripe);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INK: Ink = Ink { base: 1, leaf: 2, accent: 3 };

    #[test]
    fn open_fan_has_two_leaves_and_a_folded_lip() {
        let mut cells = Vec::new();
        let mut p = Leaf { out: &mut cells, turn: 0, row: 2, root: 3 };
        fan(&mut p, INK, 4, true, true);
        assert_eq!(cells.len(), 11);
        assert!(cells.contains(&Cell { at: [5, 3, 3], rgb: INK.accent }));
        assert!(cells.contains(&Cell { at: [1, 1, 2], rgb: shade(INK.leaf, 82) }));
    }

    #[test]
    fn ripe_awn_carries_its_grain_below_the_elbow() {
        let mut cells = Vec::new();
        let mut p = Leaf { out: &mut cells, turn: 0, row: 2, root: 3 };
        awn(&mut p, INK, 4, true);
        assert_eq!(cells.len(), 9);
        assert_eq!(cells.iter().filter(|c| c.rgb == INK.accent).map(|c| c.at).collect::<Vec<_>>(),
            [[6, 2, 3]]);
    }

    #[test]
    fn newly_grazed_runner_keeps_the_root_and_offset_daughter_node() {
        let mut cells = Vec::new();
        let mut p = Leaf { out: &mut cells, turn: 0, row: 2, root: 3 };
        runner(&mut p, INK, 0, 0, false);
        assert_eq!(cells.iter().map(|c| c.at).collect::<Vec<_>>(),
            [[1, 0, 2], [2, 0, 2], [3, 0, 2], [3, 0, 3]]);
        assert!(cells.iter().all(|c| c.rgb == INK.base));
    }
    #[test]
    fn curing_to_the_grazing_floor_keeps_straw_on_occupied_roots() {
        let mut f = FaceIn {
            site: Site { x: 0, y: 0, z: 0 }, species: Species::Springturf,
            cover: 1.0, fill: 0.25, size: 1.0, cured: true, stripped: true,
            moisture: 0.0, defence: 0.0, parcel: 0.0,
            colours: super::super::Colours { wood: 0x181870, crown: 0x42c5f8, heart: 0xbfebff, straw: 0xbfa061 },
        };
        for look in LOOKS {
            let mut dry = Vec::new();
            let mut cut = Vec::new();
            for x in 0..32 {
                f.site.x = x;
                f.cured = true;
                look.cells(&f, &Neighbours::alone(), Level::Near, &Env::default(), &mut dry);
                f.cured = false;
                look.cells(&f, &Neighbours::alone(), Level::Near, &Env::default(), &mut cut);
            }
            assert!(dry.iter().any(|c| c.at[1] > 0 && c.rgb == f.colours.straw));
            assert!(cut.iter().all(|c| c.at[1] == 0 && c.rgb == f.colours.wood));
        }
    }

    #[test]
    fn a_ripe_grain_never_turns_the_whole_coarse_stalk_into_a_seed() {
        let mut face = FaceIn {
            site: Site { x: 0, y: 1, z: 0 }, species: Species::Springturf,
            cover: 1.0, fill: 1.0, size: 1.0, cured: false, stripped: false,
            moisture: 1.0, defence: 0.0, parcel: 1.0,
            colours: super::super::Colours { wood: 1, crown: 0x4070a0, heart: 0xaaf8ff, straw: 4 },
        };
        let mut cells = Vec::new();
        for x in 0..128 {
            face.site.x = x;
            Grass::Awn.cells(&face, &Neighbours::alone(), Level::Mid, &Env::default(), &mut cells);
        }
        assert!(cells.iter().any(|c| c.at == [0, 0, 0]));
        assert!(cells.iter().all(|c| c.rgb != face.colours.heart || c.at == [0, 1, 0]));
    }

}

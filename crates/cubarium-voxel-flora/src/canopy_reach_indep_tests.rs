//! **RUNNER-SEARCH, independent pass: the canopy gate's skipping changes no reading.**
//!
//! [`canopy_light_with`] reads a newcomer's light from the stands near it, and skips a stand
//! farther from the newcomer's column, along `x` or `z`, than its own species can ever reach
//! ([`species_shade_reach`]), and (through the column index) a column holding no species
//! that reaches that far. The contract tested here:
//!
//! - R1: the reading through the index is the reading without it, to the bit, and both are
//!   the documented rule applied to **every** stand of the world with no window at all
//!   ([`oracle`]): each foliage layer of another site's stand (or of the newcomer's own face's
//!   plant, when the newcomer shares the face) shades each of the newcomer's layers by
//!   [`shade_share`] times its optical depth when the newcomer's column lies in the layer's
//!   disc, the sky through the summed depth averaged over the newcomer's layers by stock,
//!   through the light response. The oracle sums the stands in list order and the function
//!   in its window's order, so the two agree within a relative 1e-9 (a few hundred
//!   reordered terms of size at most a few hundred move the sum by under 1e-10 relative);
//!   a missing or extra layer moves it by its whole optical depth.
//! - R2: [`species_shade_reach`] bounds every foliage disc of its species at every wood
//!   (both ends of `crown_radius_m`, a decreasing range, a capped seedling, zero radius),
//!   over this file's anatomy and the shipped one; and removing every stand beyond its own
//!   species' reach of the newcomer leaves the rule's reading unchanged to the bit.
//! - R3: after the edits the plant step makes to the list (births, deaths, a cover replaced
//!   on its face, a stand moved within and across slabs, places settled), each repaired as
//!   the step repairs the index, the reading through it is still the reading without it.
//!
//! Every species number the shade reads is set here ([`config`]); no tuned default is read
//! by an assertion except as an input to the R2 law.

use cubarium_voxel::{Topology, World, Wrap, fixture};

use crate::columns::StandColumns;
use crate::seeds::newborn_stand;
use crate::step::{canopy_light, canopy_light_with, insert_sorted_at, light_response, settle_places_at, species_shade_reach};
use crate::{FaceLayer, FloraConfig, FloraLedger, Layer, LayerKind, MAX_FOLIAGE_LAYERS, Profile, Site, Species, Stand, shade_share};

const VOXEL_M: f64 = 0.25;
const WOOD_MAX: f64 = 10.0;

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / (1u64 << 31) as f64
    }
}

fn leaf(kind: LayerKind, band: [f64; 2], radius: f64, share: f64) -> Layer {
    Layer { kind, band, radius, share, porosity: 0.2 }
}

fn trunk(band: [f64; 2]) -> Layer {
    Layer { kind: LayerKind::Trunk, band, radius: 0.1, share: 0.0, porosity: 0.0 }
}

fn stage(wood_fraction_max: f64, height_m_max: Option<f64>, layers: Vec<Layer>) -> Profile {
    Profile { wood_fraction_max, height_m_max, layers }
}

/// The anatomy every test here reads, at `voxel_m` a cell. At 0.25 m: the vaulttree's
/// widest disc is exactly 4 cells at full wood (an integer radius: a stand four cells off
/// along an axis is on the disc's edge), the umbrellafrond's crown shrinks with wood
/// (`[0.6, 0.3]`, 2.4 cells at its smallest), the lanternberry is a capped seedling, the
/// springturf and the stonecushion have no crown radius at all, the velvetpad is a cover
/// two cells wide. Depth per stock `k · SLA · kg = 2.5`, porosity 0.2 on every leaf layer.
fn config_at(voxel_m: f64) -> FloraConfig {
    use LayerKind::{Drape, Foliage, Mat};
    let mut c = FloraConfig::for_voxel_size(voxel_m);
    // The oracle's law lets the porosity through (the shade law before the light rule,
    // 2026-12-14); this fixture tests the index against it, so it keeps that law.
    c.porous_crowns = true;
    c.light_extinction_k = 0.5;
    c.min_layer_area_m2 = 0.02;
    let one = |kind| vec![stage(1.0, None, vec![leaf(kind, [0.0, 1.0], 1.0, 1.0)])];
    for sp in Species::ALL {
        let (radius_m, height_m, cover, profile) = match sp {
            Species::Vaulttree => ([0.25, 1.0], [0.5, 3.0], false, vec![
                stage(0.3, None, vec![leaf(Foliage, [0.5, 1.0], 0.5, 1.0)]),
                stage(1.0, None, vec![trunk([0.0, 0.5]), leaf(Foliage, [0.3, 0.6], 0.75, 0.4), leaf(Foliage, [0.6, 1.0], 1.0, 0.6)]),
            ]),
            Species::Umbrellafrond => ([0.6, 0.3], [1.0, 2.0], false, vec![stage(1.0, None, vec![leaf(Foliage, [0.4, 1.0], 1.0, 1.0)])]),
            Species::Lanternberry => ([0.25, 0.5], [0.3, 1.0], false, vec![
                stage(0.2, Some(0.125), vec![leaf(Foliage, [0.0, 1.0], 1.0, 1.0)]),
                stage(1.0, None, vec![trunk([0.0, 0.2]), leaf(Foliage, [0.2, 1.0], 1.0, 1.0)]),
            ]),
            Species::Velvetpad => ([0.1, 0.55], [0.1, 0.25], true, one(Mat)),
            Species::Springturf => ([0.0, 0.0], [0.05, 0.1], true, one(Mat)),
            Species::Stonecushion => ([0.0, 0.0], [0.3, 0.5], false, one(Foliage)),
            Species::Bloomcrown => ([0.0, 0.125], [0.2, 0.6], false, one(Foliage)),
            Species::Siphonreed => ([0.1, 0.2], [0.5, 1.5], false, vec![stage(1.0, None, vec![leaf(Drape, [0.3, 1.0], 0.5, 1.0)])]),
            Species::Glowcap => ([0.0, 0.25], [0.05, 0.15], false, one(Foliage)),
        };
        let sc = c.species_mut(sp);
        sc.crown_radius_m = radius_m;
        sc.crown_height_m = height_m;
        sc.ground_cover = cover;
        sc.profile = profile;
        sc.wood_max = WOOD_MAX;
        sc.light_half = 0.3;
        sc.specific_leaf_area_m2_per_kg = 10.0;
        sc.foliage_kg_per_unit = 0.5;
    }
    c
}

fn config() -> FloraConfig {
    config_at(VOXEL_M)
}

/// The plants a newcomer can be; tops drawn one in twelve a vaulttree.
const PLANTS: [Species; 8] = [
    Species::Vaulttree,
    Species::Umbrellafrond,
    Species::Lanternberry,
    Species::Bloomcrown,
    Species::Stonecushion,
    Species::Siphonreed,
    Species::Springturf,
    Species::Velvetpad,
];
const TOPS: [Species; 12] = [
    Species::Vaulttree,
    Species::Umbrellafrond,
    Species::Lanternberry,
    Species::Bloomcrown,
    Species::Stonecushion,
    Species::Siphonreed,
    Species::Springturf,
    Species::Velvetpad,
    Species::Springturf,
    Species::Velvetpad,
    Species::Bloomcrown,
    Species::Stonecushion,
];
const WOODY: [Species; 5] = [Species::Vaulttree, Species::Umbrellafrond, Species::Lanternberry, Species::Bloomcrown, Species::Siphonreed];

fn world(topology: Topology, width: u32, depth: u32) -> World {
    let mut c = fixture::config(width, 12, depth, topology);
    c.voxel_m = VOXEL_M;
    World::empty(c)
}

/// A stand of `species` in `place` on `site`: a third at full wood (its widest crown), the
/// rest anywhere up to a tenth past `wood_max`, each foliage layer holding up to 1.5.
fn stand(config: &FloraConfig, rng: &mut Lcg, site: Site, species: Species, place: FaceLayer) -> Stand {
    let mut s = newborn_stand(config, site, species);
    s.place = place;
    s.wood = if rng.below(3) == 0 { WOOD_MAX } else { 1.1 * WOOD_MAX * rng.unit() };
    for k in 0..MAX_FOLIAGE_LAYERS {
        s.layer_stock[k] = 1.5 * rng.unit();
    }
    s
}

/// A full-grown stand, every foliage layer holding 1.
fn grown(config: &FloraConfig, site: Site, species: Species, place: FaceLayer) -> Stand {
    let mut s = newborn_stand(config, site, species);
    s.place = place;
    s.wood = WOOD_MAX;
    s.layer_stock = [1.0; MAX_FOLIAGE_LAYERS];
    s
}

/// Stands on `density` % of the columns at `y` 1..=3; a third of the faces with a woody
/// plant beneath, a fifth with a glowcap, an eighth of the columns with a second face three
/// above (a column at two heights). Sorted as the layer keeps them.
fn stands(config: &FloraConfig, rng: &mut Lcg, width: u32, depth: u32, density: u64) -> crate::StandStore {
    let mut out = Vec::new();
    for x in 0..width {
        for z in 0..depth {
            if rng.below(100) >= density {
                continue;
            }
            let y = 1 + rng.below(3) as u32;
            let mut faces = vec![y];
            if rng.below(8) == 0 {
                faces.push(y + 3);
            }
            for y in faces {
                let site = Site { x, y, z };
                let sp = TOPS[rng.below(TOPS.len() as u64) as usize];
                out.push(stand(config, rng, site, sp, FaceLayer::Plant));
                if rng.below(3) == 0 {
                    let sp = WOODY[rng.below(WOODY.len() as u64) as usize];
                    out.push(stand(config, rng, site, sp, FaceLayer::Under));
                }
                if rng.below(5) == 0 {
                    out.push(stand(config, rng, site, Species::Glowcap, FaceLayer::Fungus));
                }
            }
        }
    }
    out.sort_by_key(|s| config.stand_key(s));
    out.into()
}

/// Columns apart along `x` and along `z`, the shorter way round where the world wraps.
fn apart(wrap: Wrap, a: Site, b: Site) -> (i64, i64) {
    (
        wrap.dx(i64::from(a.x), i64::from(b.x)).abs(),
        wrap.dz(i64::from(a.z), i64::from(b.z)).abs(),
    )
}

fn cheb(wrap: Wrap, a: Site, b: Site) -> i64 {
    let (dx, dz) = apart(wrap, a, b);
    dx.max(dz)
}

struct Reading {
    light: f64,
    /// Indices into the list of the stands that shade the newcomer at all.
    shaders: Vec<usize>,
}

/// **The rule, on every stand, with no window**: see the module docs. Reads the layers
/// through [`crate::layer_iter`], the band overlap through [`shade_share`], distances
/// through the world's own [`Wrap`].
fn oracle(config: &FloraConfig, list: &[Stand], wrap: Wrap, open: f64, receiver: &Stand) -> Reading {
    let leaves = |s: &Stand| crate::layer_iter(config, s, VOXEL_M).filter(|l| l.kind.bears_foliage()).collect::<Vec<_>>();
    let mine = leaves(receiver);
    let cover = config.species(receiver.species).ground_cover;
    let mut over = vec![0.0f64; mine.len()];
    let mut shaders = Vec::new();
    for (i, s) in list.iter().enumerate() {
        if s.site == receiver.site && (cover || s.place == FaceLayer::Fungus || receiver.place == FaceLayer::Fungus) {
            continue;
        }
        let (dx, dz) = apart(wrap, s.site, receiver.site);
        let d2 = (dx * dx + dz * dz) as f64;
        let mut shades = false;
        for above in leaves(s) {
            if d2 > above.radius_v * above.radius_v {
                continue;
            }
            for (k, layer) in mine.iter().enumerate() {
                let f = shade_share(above.band_v, layer.band_v);
                if f > 0.0 {
                    over[k] += f * above.optical_depth;
                    shades = true;
                }
            }
        }
        if shades {
            shaders.push(i);
        }
    }
    let total: f64 = mine.iter().map(|l| l.stock).sum();
    let (mut l, mut weighed) = (0.0, 0.0);
    for (k, layer) in mine.iter().enumerate() {
        let wgt = if total > 0.0 { layer.stock } else { layer.share };
        if wgt > 0.0 {
            l += wgt * open * (-over[k]).exp();
            weighed += wgt;
        }
    }
    let l = if weighed > 0.0 { l / weighed } else { open };
    Reading { light: light_response(config.species(receiver.species), l), shaders }
}

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

/// The newcomer's reading by the scan and through the index: equal to the bit, and the
/// rule's within the reorder tolerance. Returns the rule's reading.
fn check(config: &FloraConfig, list: &crate::StandStore, cols: &StandColumns, world: &World, open: f64, nb: &Stand, what: &str) -> Reading {
    let view = world.view();
    let scan = canopy_light(config, list, &view, open, nb);
    let indexed = canopy_light_with(config, list, &view, open, nb, Some(cols));
    assert_eq!(scan.to_bits(), indexed.to_bits(), "{what}: index {indexed} vs scan {scan}, newcomer {:?} {:?}", nb.species, nb.site);
    let rule = oracle(config, &list.to_vec(), view.config.wrap(), open, nb);
    assert!(
        close(scan, rule.light),
        "{what}: scan {scan} vs the rule {}, newcomer {:?} {:?}, shaders {:?}",
        rule.light,
        nb.species,
        nb.site,
        rule.shaders.iter().map(|&i| (list[i].species, list[i].site, list[i].place, list[i].wood)).collect::<Vec<_>>()
    );
    rule
}

/// A newcomer: half on a held face, half anywhere (`y` up to 6); every fifth on a seam
/// corner or edge.
fn newcomer(config: &FloraConfig, rng: &mut Lcg, list: &crate::StandStore, width: u32, depth: u32, k: usize) -> Stand {
    let mut site = if rng.below(2) == 0 && !list.is_empty() {
        list[rng.below(list.len() as u64) as usize].site
    } else {
        Site { x: rng.below(u64::from(width)) as u32, y: 1 + rng.below(6) as u32, z: rng.below(u64::from(depth)) as u32 }
    };
    if k % 5 == 0 {
        site.x = [0, width - 1, rng.below(u64::from(width)) as u32][k / 5 % 3];
        site.z = [0, depth - 1, 0, depth - 1, rng.below(u64::from(depth)) as u32][k / 5 % 5];
    }
    newborn_stand(config, site, PLANTS[rng.below(PLANTS.len() as u64) as usize])
}

#[derive(Debug, Default)]
struct Classes {
    newcomers: usize,
    /// Shaded by a stand at the farthest distance its species can shade, one inside its
    /// reach (the bound is `ceil(widest disc) + 1`, so a stand at exactly its reach never
    /// shades).
    shaded_at_edge: usize,
    /// ... and that stand the widest-crowned species, on its disc's exact edge.
    widest_at_edge: usize,
    /// A stand exactly at its species' reach / one beyond it, of the newcomer.
    at_reach: usize,
    beyond: usize,
    /// Shaded by a stand at its species' reach (expected never: see above).
    shaded_at_reach: usize,
    lit: usize,
    dark: usize,
    seam_x: usize,
    seam_z: usize,
    /// Shaded by a stand of zero crown radius (its own face only) / by a stand on a column
    /// holding three species.
    by_zero_radius: usize,
    by_crowded: usize,
}

/// R1 and R2's consequence over a fixed-seed sweep: rings and tori, odd and even sizes,
/// worlds narrower than the window (it wraps onto itself in `x`, in `z`, or both), worlds
/// where the index gathers rows, newcomers on the seams. The sweep must not be vacuous.
#[test]
fn the_reading_through_the_index_and_without_it_is_the_rule_on_every_stand() {
    let config = config();
    let reaches = species_shade_reach(&config, VOXEL_M);
    let widest = reaches.into_iter().max().unwrap();
    let window = 2 * widest + 1;
    // (topology, width, depth, density %)
    let worlds = [
        (Topology::Ring, 24u32, 20u32, 45u64),
        (Topology::Torus, 23, 17, 45),
        (Topology::Torus, 12, 12, 30),
        (Topology::Torus, 9, 7, 45),
        (Topology::Ring, 8, 31, 45),
        (Topology::Torus, 31, 10, 25),
        (Topology::Torus, window as u32, window as u32, 45),
    ];
    // The worlds cover every path: rows gathered (depth past the window), whole slabs (depth
    // within it), every slab (width within it).
    assert!(worlds.iter().any(|w| i64::from(w.2) > window) && worlds.iter().any(|w| i64::from(w.2) <= window));
    assert!(worlds.iter().any(|w| i64::from(w.1) <= window) && worlds.iter().any(|w| i64::from(w.1) > window));
    let mut rng = Lcg(0x2026_1213_c0de);
    let mut c = Classes::default();
    for (topology, width, depth, density) in worlds {
        let w = world(topology, width, depth);
        let wrap = w.view().config.wrap();
        let list = stands(&config, &mut rng, width, depth, density);
        let cols = StandColumns::build(&list, width, depth).expect("in range");
        let all = list.to_vec();
        let crowded = |s: &Stand| {
            let mut bits = 0u32;
            for o in all.iter().filter(|o| (o.site.x, o.site.z) == (s.site.x, s.site.z)) {
                bits |= 1 << o.species.index();
            }
            bits.count_ones() >= 3
        };
        for k in 0..150 {
            let nb = newcomer(&config, &mut rng, &list, width, depth, k);
            let open = 0.5 + 0.5 * rng.unit();
            let what = format!("{topology:?} {width}x{depth} #{k}");
            let rule = check(&config, &list, &cols, &w, open, &nb, &what);

            // R2's consequence: every stand beyond its own species' reach removed, the
            // rule reads the same to the bit (its sum keeps the order of the rest), and so
            // does the function.
            let near: Vec<Stand> = all.iter().filter(|s| cheb(wrap, s.site, nb.site) <= reaches[s.species.index()]).copied().collect();
            let pruned = oracle(&config, &near, wrap, open, &nb);
            assert_eq!(pruned.light.to_bits(), rule.light.to_bits(), "{what}: pruning past the reach changed the rule's reading");
            let near_store: crate::StandStore = near.clone().into();
            let scan = canopy_light(&config, &list, &w.view(), open, &nb);
            assert_eq!(canopy_light(&config, &near_store, &w.view(), open, &nb).to_bits(), scan.to_bits(), "{what}: pruning changed the reading");

            c.newcomers += 1;
            let mut flags = [false; 8];
            for s in &all {
                let (d, own) = (cheb(wrap, s.site, nb.site), reaches[s.species.index()]);
                flags[0] |= d == own;
                flags[1] |= d == own + 1;
            }
            for &i in &rule.shaders {
                let s = &all[i];
                let (d, own) = (cheb(wrap, s.site, nb.site), reaches[s.species.index()]);
                assert!(d <= own, "{what}: {:?} at {d} shades past its reach {own}", s.species);
                flags[2] |= d == own;
                flags[3] |= d == own - 1 && d >= 1;
                flags[4] |= own == widest && d == own - 1;
                flags[5] |= u64::from(s.site.x.abs_diff(nb.site.x)) as i64 != apart(wrap, s.site, nb.site).0;
                flags[6] |= u64::from(s.site.z.abs_diff(nb.site.z)) as i64 != apart(wrap, s.site, nb.site).1;
                flags[7] |= config.species(s.species).crown_radius_m == [0.0, 0.0];
                c.by_crowded += usize::from(crowded(s));
            }
            c.at_reach += usize::from(flags[0]);
            c.beyond += usize::from(flags[1]);
            c.shaded_at_reach += usize::from(flags[2]);
            c.shaded_at_edge += usize::from(flags[3]);
            c.widest_at_edge += usize::from(flags[4]);
            c.seam_x += usize::from(flags[5]);
            c.seam_z += usize::from(flags[6]);
            c.by_zero_radius += usize::from(flags[7]);
            c.lit += usize::from(rule.shaders.is_empty());
            c.dark += usize::from(rule.light < 1e-6 * light_response(config.species(nb.species), open));
        }
    }
    eprintln!("reaches {reaches:?}, window {window}: {c:?}");
    for (name, n) in [
        ("shaded at the farthest distance its species can shade", c.shaded_at_edge),
        ("shaded by the widest species on its disc's edge", c.widest_at_edge),
        ("a stand exactly at its reach", c.at_reach),
        ("a stand one beyond its reach", c.beyond),
        ("fully lit", c.lit),
        ("fully dark", c.dark),
        ("shaded across the x seam", c.seam_x),
        ("shaded across the z seam", c.seam_z),
        ("shaded by a zero-radius stand", c.by_zero_radius),
        ("shaded from a column of three species", c.by_crowded),
    ] {
        assert!(n > 0, "the sweep never had a newcomer {name}: {c:?}");
    }
}

/// Hand-worked: one full-grown vaulttree (widest layer exactly 4 cells, `[0.6, 1.0]` of 12
/// voxels; the `[0.3, 0.6]` layer 3 cells) at `(1, 1, 1)` on a 16 × 16 world, and a
/// springturf newcomer (a mat well under 2 voxels tall) on the floor. Each layer over it
/// adds its whole optical depth (its band clears the newcomer's), `2.5 · 0.8 · 1 / (π r_m²)`:
/// `2/π` for the 1 m disc and `2/(π · 0.5625)` for the 0.75 m one.
#[test]
fn a_full_grown_widest_crown_shades_to_its_disc_edge_across_either_seam() {
    let config = config();
    let pi = std::f64::consts::PI;
    let outer = 2.0 / pi;
    let inner = 2.0 / (pi * 0.5625);
    let tree = grown(&config, Site { x: 1, y: 1, z: 1 }, Species::Vaulttree, FaceLayer::Plant);
    for topology in [Topology::Ring, Topology::Torus] {
        let w = world(topology, 16, 16);
        let list: crate::StandStore = vec![tree].into();
        let cols = StandColumns::build(&list, 16, 16).expect("in range");
        let torus = topology == Topology::Torus;
        // (x, z, optical depth over the newcomer)
        let cases = [
            (5, 1, outer),                                // 4 along x: the disc's edge
            (6, 1, 0.0),                                  // 5 along x: past it
            (13, 1, outer),                               // 4 along x across the x seam
            (12, 1, 0.0),                                 // 5 across the x seam
            (1, 13, if torus { outer } else { 0.0 }),     // 4 across the z seam (12 on a ring)
            (1, 12, 0.0),                                 // 5 across it, 11 on a ring
            (15, 15, outer + inner),                      // (2, 2) across both seams on the torus
            (3, 3, outer + inner),                        // (2, 2)
            (4, 5, 0.0),                                  // (3, 4): 25 > 16
            (4, 3, outer),                                // (3, 2): 13 in the outer, past the inner's 9
        ];
        for (x, z, depth) in cases {
            let (x, z, depth) = (x, z, if !torus && (x, z) == (15, 15) { 0.0 } else { depth });
            let nb = newborn_stand(&config, Site { x, y: 1, z }, Species::Springturf);
            let top = crate::layer_iter(&config, &nb, VOXEL_M).map(|l| l.band_v[1]).fold(0.0, f64::max);
            assert!(top < 3.0, "the newcomer's mat is under the tree's lowest leaf band: {top}");
            let open = 0.8;
            let want = light_response(config.species(Species::Springturf), open * (-depth).exp());
            let what = format!("{topology:?} newcomer at ({x}, {z})");
            let rule = check(&config, &list, &cols, &w, open, &nb, &what);
            let view = w.view();
            let got = canopy_light_with(&config, &list, &view, open, &nb, Some(&cols));
            assert!(close(got, want), "{what}: {got}, by hand {want} (depth {depth})");
            assert!(close(rule.light, want), "{what}: the oracle {} vs by hand {want}", rule.light);
        }
    }
}

/// R2: no foliage disc of a stand of any species at any wood admits a column farther than
/// its species' reach along `x` or `z`: the first such column on an axis, `(reach + 1, 0)`,
/// is outside the disc (and so is every column farther out). Over this file's anatomy and
/// the shipped one, at three cell sizes, from no wood to a quarter past `wood_max`, with
/// every stage boundary and the ulps either side of it.
#[test]
fn no_layer_of_any_size_reaches_past_its_species_reach() {
    let mut widest_seen = 0usize;
    for voxel_m in [0.125, 0.25, 0.5] {
        let shipped = FloraConfig::for_voxel_size(voxel_m);
        let mine = config_at(voxel_m);
        for (name, config) in [("this file's", &mine), ("shipped", &shipped)] {
            let reaches = species_shade_reach(config, voxel_m);
            for sp in Species::ALL {
                let sc = config.species(sp);
                let reach = reaches[sp.index()];
                let mut woods: Vec<f64> = (0..=500).map(|i| 1.25 * sc.wood_max * f64::from(i) / 500.0).collect();
                for p in &sc.profile {
                    let w = p.wood_fraction_max * sc.wood_max;
                    if w > 0.0 && w.is_finite() {
                        woods.extend([w, f64::from_bits(w.to_bits() - 1), f64::from_bits(w.to_bits() + 1)]);
                    }
                }
                woods.extend([sc.alive_min, sc.wood_max]);
                for wood in woods {
                    let mut s = newborn_stand(config, Site { x: 0, y: 1, z: 0 }, sp);
                    s.wood = wood;
                    for l in crate::layer_iter(config, &s, voxel_m).filter(|l| l.kind.bears_foliage()) {
                        let out = (reach + 1) as f64;
                        assert!(
                            out * out > l.radius_v * l.radius_v,
                            "{name} {sp:?} at {voxel_m} m, wood {wood}: a layer of radius {} cells reaches column {} past its reach {reach}",
                            l.radius_v,
                            reach + 1
                        );
                        widest_seen = widest_seen.max(l.radius_v.floor() as usize);
                    }
                }
            }
        }
    }
    assert!(widest_seen >= 4, "the sweep met no wide crown: {widest_seen}");
}

/// R3: the index repaired as the step repairs it follows the list's species. On a ring and
/// a torus deep enough that the index gathers rows: a column holding only a springturf
/// (reach 1) gains a full-grown vaulttree (a woody birth beneath the cover, settled to the
/// top place) and a newcomer four cells off reads its shade; the column then loses it (a
/// death) and the newcomer reads as before the birth, to the bit; a springturf is replaced on its face by a
/// velvetpad (the cover-through-cover swap: the column's count, so its offsets, unchanged;
/// only its species differ) and a newcomer two off reads the mat; a vaulttree moves to
/// another slab, and within its slab to another row. After each edit the edited stand must
/// change the probe's reading (else the case tested nothing), and every probe and 40 random
/// newcomers read the same through the index and without it, and the rule's light.
#[test]
fn the_index_follows_births_deaths_swaps_and_moves() {
    let config = config();
    let reaches = species_shade_reach(&config, VOXEL_M);
    let widest = reaches.into_iter().max().unwrap();
    let mut rng = Lcg(0x5eed_0003);
    for (topology, width, depth) in [(Topology::Ring, 21u32, 18u32), (Topology::Torus, 24, 20)] {
        assert!(2 * widest + 1 < i64::from(depth), "the index must gather rows here");
        let w = world(topology, width, depth);
        let mut list = stands(&config, &mut rng, width, depth, 30);
        let open = 0.9;
        let at = |x: i64, y: u32, z: i64| Site { x: x.rem_euclid(i64::from(width)) as u32, y, z: z.rem_euclid(i64::from(depth)) as u32 };
        // The scenario columns, near the seams on the torus (the probes read across them).
        let (gx, gz) = if topology == Topology::Torus { (1i64, 1i64) } else { (6, 6) };
        let g = at(gx, 2, gz);
        let probe_g = newborn_stand(&config, at(gx - 4, 2, gz), Species::Springturf);
        // Four rows off, across the z seam on the torus (inside the world on the ring).
        let probe_gz = newborn_stand(&config, at(gx, 2, gz - 4), Species::Springturf);
        let s_site = at(12, 2, 9);
        let probe_s = newborn_stand(&config, at(14, 2, 9), Species::Springturf);

        let sweep = |list: &crate::StandStore, cols: &StandColumns, rng: &mut Lcg, what: &str| {
            for k in 0..40 {
                let nb = newcomer(&config, rng, list, width, depth, k);
                check(&config, list, cols, &w, 0.5 + 0.5 * rng.unit(), &nb, &format!("{what} #{k}"));
            }
        };
        let read = |list: &crate::StandStore, cols: &StandColumns, nb: &Stand, what: &str| check(&config, list, cols, &w, open, nb, what).light;
        let column_of = |list: &crate::StandStore, x: u32, z: u32| -> Vec<usize> { (0..list.len()).filter(|&i| (list[i].site.x, list[i].site.z) == (x, z)).collect() };

        // The index is built with a stonecushion (reach 1) alone on each scenario column, so
        // a repair that kept a column's old species would not know any wide crown there.
        for (x, z) in [(g.x, g.z), (s_site.x, s_site.z)] {
            let gone = column_of(&list, x, z);
            list.remove_at(&gone);
        }
        insert_sorted_at(&config, &mut list, vec![grown(&config, g, Species::Stonecushion, FaceLayer::Plant), grown(&config, s_site, Species::Stonecushion, FaceLayer::Plant)]);
        let mut cols = StandColumns::build(&list, width, depth).expect("in range");

        // Deaths and births: each scenario column's stonecushion gives way to a springturf.
        let mut xs = Vec::new();
        for (x, z) in [(g.x, g.z), (s_site.x, s_site.z)] {
            let gone = column_of(&list, x, z);
            list.remove_at(&gone);
            xs.push(x);
        }
        insert_sorted_at(&config, &mut list, vec![grown(&config, g, Species::Springturf, FaceLayer::Plant), grown(&config, s_site, Species::Springturf, FaceLayer::Plant)]);
        cols.repair(&list, &mut xs);
        let bare = read(&list, &cols, &probe_g, "before the birth");
        let bare_z = read(&list, &cols, &probe_gz, "before the birth");
        sweep(&list, &cols, &mut rng, &format!("{topology:?} cleared"));

        // Gain: a full-grown vaulttree born beneath the springturf, settled to the top place.
        insert_sorted_at(&config, &mut list, vec![grown(&config, g, Species::Vaulttree, FaceLayer::Under)]);
        settle_places_at(&config, &mut list, &mut FloraLedger::default(), &[g], &mut None);
        cols.repair(&list, &mut vec![g.x]);
        let tree_at = column_of(&list, g.x, g.z).into_iter().find(|&i| list[i].species == Species::Vaulttree).expect("born");
        assert_eq!(list[tree_at].place, FaceLayer::Plant, "the tree took the face's top place");
        let shaded = read(&list, &cols, &probe_g, "after the birth");
        assert!(shaded < bare * (1.0 - 1e-6), "{topology:?}: the birth must shade the probe ({shaded} vs {bare})");
        sweep(&list, &cols, &mut rng, &format!("{topology:?} after a birth"));

        let shaded_z = read(&list, &cols, &probe_gz, "after the birth");
        assert!(shaded_z < bare_z * (1.0 - 1e-6), "{topology:?}: the birth must shade the probe four rows off (across the z seam on the torus)");

        // Loss: the column's only tall crown dies; the cover beneath holds the face again.
        list.remove(tree_at);
        settle_places_at(&config, &mut list, &mut FloraLedger::default(), &[g], &mut None);
        cols.repair(&list, &mut vec![g.x]);
        let again = read(&list, &cols, &probe_g, "after the death");
        assert_eq!(again.to_bits(), bare.to_bits(), "{topology:?}: the death leaves the probe as it was");
        read(&list, &cols, &probe_gz, "after the death");
        sweep(&list, &cols, &mut rng, &format!("{topology:?} after a death"));

        // Swap: a velvetpad comes up through the springturf on its face, as the seed bank
        // publishes it (removal, insertion, settling, repair of the births' slabs).
        let count = cols.column(s_site.x, s_site.z).count();
        let before = read(&list, &cols, &probe_s, "before the swap");
        let old = column_of(&list, s_site.x, s_site.z);
        list.remove_at(&old);
        insert_sorted_at(&config, &mut list, vec![grown(&config, s_site, Species::Velvetpad, FaceLayer::Plant)]);
        settle_places_at(&config, &mut list, &mut FloraLedger::default(), &[s_site], &mut None);
        cols.repair(&list, &mut vec![s_site.x]);
        assert_eq!(cols.column(s_site.x, s_site.z).count(), count, "the swap keeps the column's count");
        let after = read(&list, &cols, &probe_s, "after the swap");
        assert!(after < before * (1.0 - 1e-6), "{topology:?}: the velvetpad must shade the probe ({after} vs {before})");
        sweep(&list, &cols, &mut rng, &format!("{topology:?} after a swap"));

        // Moves: a vaulttree to another slab (both slabs repaired by range), then within
        // its slab to another row.
        let from = at(18, 2, 3);
        let to = at(8, 2, 14);
        let mut xs = Vec::new();
        for site in [from, to] {
            let gone = column_of(&list, site.x, site.z);
            list.remove_at(&gone);
            xs.push(site.x);
        }
        insert_sorted_at(&config, &mut list, vec![grown(&config, from, Species::Vaulttree, FaceLayer::Plant)]);
        cols.repair(&list, &mut xs);
        let probe_from = newborn_stand(&config, at(18, 2, 3 + 4), Species::Springturf);
        let probe_to = newborn_stand(&config, at(8 + 3, 2, 14 + 2), Species::Springturf);
        let (from_before, to_before) = (read(&list, &cols, &probe_from, "before the move"), read(&list, &cols, &probe_to, "before the move"));
        let i = column_of(&list, from.x, from.z)[0];
        let mut moved = list.remove(i);
        moved.site = to;
        insert_sorted_at(&config, &mut list, vec![moved]);
        cols.repair_ranges(&list, &mut vec![(from.x, from.x), (to.x, to.x)]);
        let (from_after, to_after) = (read(&list, &cols, &probe_from, "after the move"), read(&list, &cols, &probe_to, "after the move"));
        assert!(from_after > from_before * (1.0 + 1e-6) && to_after < to_before * (1.0 - 1e-6), "{topology:?}: the move must change both probes");
        sweep(&list, &cols, &mut rng, &format!("{topology:?} after a move across slabs"));
        let i = column_of(&list, to.x, to.z).into_iter().find(|&i| list[i].species == Species::Vaulttree).expect("moved");
        let mut moved = list.remove(i);
        let row = at(8, 2, 14 - 6);
        let gone = column_of(&list, row.x, row.z);
        list.remove_at(&gone);
        moved.site = row;
        insert_sorted_at(&config, &mut list, vec![moved]);
        cols.repair(&list, &mut vec![to.x]);
        let to_back = read(&list, &cols, &probe_to, "after the move within the slab");
        assert!(to_back > to_after * (1.0 + 1e-6), "{topology:?}: the move within the slab must change the probe");
        let probe_row = newborn_stand(&config, at(8, 2, 14 - 6 - 4), Species::Springturf);
        read(&list, &cols, &probe_row, "the moved tree's new neighbour");
        sweep(&list, &cols, &mut rng, &format!("{topology:?} after a move within a slab"));
        assert!(cols.is_fresh(&list), "{topology:?}: the repaired index is a fresh build's");
    }
}

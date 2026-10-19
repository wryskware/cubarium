//! **The field drinks as a stand on its face drinks, and never spreads wider than one**
//! (GROUNDCOVER-PARITY, `design/groundcover-field-plan-2026-10-18.md` §3.3 drink and
//! dormancy, §8: growth and ecology comparable to today's stands): the independent test
//! pass on the flora side.
//!
//! The oracle is the stand path on the same face — `step::read_root_box`, and a stand of
//! the same species seeded on the same face with the switch off — or the plan's own
//! definition of the root box (a `(2r + 1)²` footprint, `x` wrapped and `z` clipped, rows
//! `y + 1 − depth ..= y`, soil only), worked by hand. Every knob a test leans on is set in
//! the test; no default is read back as an expected value.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Materials, World};

use crate::{Command, Flora, FloraConfig, Site, Species, SpeciesConfig};

const TURF: Species = Species::Springturf;
const COVERS: [Species; 3] = [Species::Springturf, Species::Velvetpad, Species::Stonecushion];

/// A seeded xorshift: every random fixture here is reproducible.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn world(width: u32, height: u32, depth: u32) -> World {
    World::empty(VoxelConfig {
        width,
        height,
        depth,
        voxel_m: 1.0,
        seed: 3,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    })
}

/// The pore fraction at which soil holds available water `a` (0 at the wilting point, 1 at
/// field capacity).
fn soil_pore_at(a: f64) -> f64 {
    let wp = Materials::DEFAULT.wilting_point(Material::Soil);
    wp + a * (Materials::DEFAULT.field_capacity(Material::Soil) - wp)
}

/// Turn the air voxel `(x, y, z)` into `material` holding `pore` of its capacity.
fn put(w: &mut World, x: i64, y: u32, z: u32, material: Material, pore: f64) {
    let want = pore * Materials::DEFAULT.pore_capacity(material) * w.config().voxel_volume();
    if want > 0.0 {
        let got = w.apply(WorldCommand::AddWater { x, y, z, volume_m3: want });
        assert!((got - want).abs() < 1e-12, "fixture: the void took {got} of {want}");
    }
    w.apply(WorldCommand::SetMaterial { x, y, z, material });
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs()).max(1e-12)
}

// ------------------------------------------------------------------ the root window

/// **The field's root access is the stand's root box, cell for cell** (GROUNDCOVER-PARITY
/// (2)): on 300 seeded random little worlds of soil, rock and air (pores random), at random
/// sites, root depths 1–3 and radii 0–2, `x` wrapping and `z` clipped at both edges and the
/// window clipped at the floor, the voxels [`root_access_into`] reaches are exactly the
/// voxels `read_root_box` puts in its box, each once; at side weight 1 every weight is 1
/// (the stand's equal weights), and at another side weight only the face's own column
/// weighs 1. A hand-worked case alongside: a 3-deep column under a face at `y = 1` reaches
/// only the two rows that exist.
///
/// Catches: the field reading each column's top soil cell only (the bug this package
/// fixed: cured early, woke in one sweep); a window one row too deep or too shallow, or not
/// clipped at the floor; `z` wrapped instead of clipped; a weight on the wrong column.
///
/// [`root_access_into`]: crate::groundcover::root_access_into
#[test]
fn root_access_is_the_stand_root_box_cell_for_cell_on_random_profiles() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mats = [Material::Soil, Material::Soil, Material::Rock, Material::Air];
    let mut multi_row = 0usize;
    for case in 0..300 {
        let radius = rng.below(3) as u32;
        let width = (2 * radius + 1) as u64 + rng.below(4);
        let depth = 1 + rng.below(4);
        let height = 6u32;
        let mut w = world(width as u32, height, depth as u32);
        for z in 0..depth as u32 {
            for x in 0..width as i64 {
                for y in 1..height - 1 {
                    let m = mats[rng.below(mats.len() as u64) as usize];
                    if m != Material::Air {
                        put(&mut w, x, y, z, m, if m == Material::Soil { rng.unit() } else { 0.0 });
                    }
                }
            }
        }
        let site = Site { x: rng.below(width) as u32, y: rng.below(u64::from(height - 1)) as u32, z: rng.below(depth) as u32 };
        let root_depth = 1 + rng.below(3) as u32;
        let view = w.view();
        let (mut box_, mut drinkable) = (Vec::new(), Vec::new());
        crate::step::read_root_box(&view, site, root_depth, radius, 0.9, &mut box_, &mut drinkable);
        let mut want: Vec<u32> = box_.iter().map(|&i| i as u32).collect();
        want.sort_unstable();
        let mut got = Vec::new();
        crate::groundcover::root_access_into(&view, site, root_depth, radius, 1.0, &mut got);
        let mut cells: Vec<u32> = got.iter().map(|e| e.0).collect();
        cells.sort_unstable();
        assert_eq!(cells, want, "case {case}: {site:?} depth {root_depth} radius {radius} on {width}×{depth}");
        assert!(got.iter().all(|e| e.1 == 1.0), "case {case}: side weight 1 is the stand's equal weights");
        let mut cols = std::collections::BTreeMap::<(u32, u32), usize>::new();
        for &i in &want {
            let (x, z) = (i % width as u32, (i / width as u32) % depth as u32);
            *cols.entry((x, z)).or_default() += 1;
        }
        multi_row += usize::from(cols.values().any(|&n| n > 1));

        let side = 0.37;
        let mut weighed = Vec::new();
        crate::groundcover::root_access_into(&view, site, root_depth, radius, side, &mut weighed);
        assert_eq!(weighed.len(), got.len(), "case {case}: the side weight changes no cell");
        for (i, wt) in weighed {
            let (x, z) = (i % width as u32, (i / width as u32) % depth as u32);
            let own = (x, z) == (site.x, site.z);
            assert_eq!(wt, if own { 1.0 } else { side }, "case {case}: voxel {i} at column ({x}, {z})");
        }
    }
    assert!(multi_row > 50, "only {multi_row} cases read more than one row of a column: the window was hardly tested");

    // By hand: soil at y = 0..=2 of one column (y = 0 is bedrock in this world: no soil),
    // a face at y = 1 with a 3-deep window reaches rows 0 and 1 only — row 1 the soil.
    let mut w = world(1, 6, 1);
    for y in 1..=2 {
        put(&mut w, 0, y, 0, Material::Soil, 0.5);
    }
    let mut got = Vec::new();
    crate::groundcover::root_access_into(&w.view(), Site { x: 0, y: 1, z: 0 }, 3, 0, 1.0, &mut got);
    assert_eq!(got, vec![(w.config().index(0, 1, 0) as u32, 1.0)], "the window clipped at the floor; y = 2 is above the face");
}

/// A 5 × 3 soil slab, rows `y = 1..=3`, the support at `y = 3`, each soil cell's available
/// water `a(x, y, z)`; one void row on top.
fn slab(a: impl Fn(u32, u32, u32) -> f64) -> World {
    let mut w = world(5, 8, 3);
    for z in 0..3 {
        for x in 0..5u32 {
            for y in 1..=3 {
                put(&mut w, i64::from(x), y, z, Material::Soil, soil_pore_at(a(x, y, z)));
            }
        }
    }
    w
}

/// The turf alone, its root box 2 deep and 1 wide, its moisture ramp linear and wide
/// (`μ = a / 2` for `a` in `[0, 2]`), no dark damp, no standing-water need, no curing, no
/// propagules; the field's side weight 1 (a stand's equal weights); `field` the switch.
fn drink_config(field: bool) -> FloraConfig {
    let mut c = FloraConfig {
        groundcover_field: field,
        groundcover_root_side_weight: 1.0,
        groundcover_founder_cover: 1.0,
        ..FloraConfig::default()
    };
    for s in COVERS {
        let sc = c.species_mut(s);
        sc.cure_after_s = 0.0;
        sc.cure_max_s = 0.0;
        sc.propagule_rate = 0.0;
    }
    let t = c.species_mut(TURF);
    t.rooting_depth = 2;
    t.rooting_radius = 1;
    t.wilt_water = 0.0;
    t.full_water = 2.0;
    t.dark_damp = 0.0;
    t.water_depth_min_m = 0.0;
    c
}

/// One turf on `site`, as a stand (switch off) and as a field cell (switch on), each on its
/// own copy of the world, stepped `steps` plant steps; after every step `each(step, stand,
/// field stock)`.
fn side_by_side(
    world: &World,
    off: FloraConfig,
    on: FloraConfig,
    site: Site,
    steps: usize,
    prepare: impl Fn(&mut Flora, &mut Flora),
    mut each: impl FnMut(usize, &crate::Stand, &crate::groundcover::CoverStock),
) {
    let (mut w_off, mut w_on) = (world.clone(), world.clone());
    let mut stand = Flora::new(off);
    let mut field = Flora::new(on);
    let wood = stand.config().species(TURF).wood_max;
    assert!(stand.apply(&w_off, Command::SeedOnFace { site, species: TURF, wood }), "fixture: the stand");
    assert!(field.apply(&w_on, Command::SeedOnFace { site, species: TURF, wood }), "fixture: the field cell");
    assert_eq!(stand.stands.len(), 1, "fixture: one stand");
    assert!(field.stands.is_empty() && field.field.cell_at(site).is_some(), "fixture: one field cell");
    prepare(&mut stand, &mut field);
    for k in 1..=steps {
        stand.step(&mut w_off);
        field.step(&mut w_on);
        let st = stand.stands.iter().find(|s| s.site == site).expect("the stand lives");
        let s = field.field.cell_at(site).and_then(|c| c.stock(TURF)).expect("the field stock lives");
        each(k, st, s);
    }
}

/// **The field reads the moisture and the saturated share a stand on its face reads**
/// (GROUNDCOVER-PARITY (2), plan §3.3.2: the 3×3×2 root box). A slab whose top row is near
/// the wilting point and whose row under it is wet, its columns differing, and a quarter of
/// the box's cells saturated: the field stock's moisture equals the stand's, and both equal
/// the species' ramp of the hand-computed mean available water over the 3 × 2 box cells on
/// the clipped `z` edge (the face at `z = 0`) and the 3 × 3 × 2 in the middle; the field's
/// aeration stress (driven by the saturated share) equals the stand's.
///
/// Catches: the top cell alone (it reads near the wilting point and its moisture is a
/// fraction of the stand's); a weighted mean whose side weight is not the stand's; a
/// saturated share counted over different cells.
#[test]
fn the_field_reads_the_moisture_and_saturation_a_stand_on_its_face_reads() {
    let sat_pore = 0.97;
    // a(x, y, z): top row dry, the row under it wet, the face's column wettest; the cells
    // under columns x = 0 and x = 3 at y = 2 saturated (pore 1.0 ≥ 0.97).
    let (wp, fc) = (Materials::DEFAULT.wilting_point(Material::Soil), Materials::DEFAULT.field_capacity(Material::Soil));
    // The available water of a full pore: `soil_pore_at` of it is 1.
    let a_full = (1.0 - wp) / (fc - wp);
    let a_of = move |x: u32, y: u32, z: u32| -> f64 {
        match y {
            2 if x == 0 || x == 3 => a_full,
            3 => 0.05 + 0.02 * f64::from(x) + 0.01 * f64::from(z),
            2 => 0.7 + 0.05 * f64::from(x),
            _ => 0.9,
        }
    };
    let w = slab(a_of);
    // Each cell's available water as the world now holds it, `(pore − wp) / (fc − wp)`.
    let held = w.clone();
    let a_at = |x: u32, y: u32, z: u32| {
        let v = held.view();
        let pore = v.pore(v.config.index(i64::from(x), y, z));
        ((pore - wp) / (fc - wp)).max(0.0)
    };
    for z in 0..3 {
        for x in [0u32, 3] {
            let v = held.view();
            assert!(v.pore(v.config.index(i64::from(x), 2, z)) >= sat_pore, "fixture: ({x}, 2, {z}) saturated");
        }
    }
    let mut off = drink_config(false);
    off.species_mut(TURF).saturated_pore = sat_pore;
    off.species_mut(TURF).transpiration_m3_per_s = 0.0;
    let on = FloraConfig { groundcover_field: true, ..off.clone() };
    let mut seen_sat = 0usize;
    let mut stressed = 0usize;
    for site in [Site { x: 1, y: 3, z: 0 }, Site { x: 4, y: 3, z: 1 }] {
        // The box by its definition: |dx| ≤ 1 (x wrapped), |dz| ≤ 1 (z clipped), y 2..=3.
        let (mut sum, mut n, mut sat) = (0.0, 0usize, 0usize);
        for dz in -1i64..=1 {
            let z = i64::from(site.z) + dz;
            if !(0..3).contains(&z) {
                continue;
            }
            for dx in -1i64..=1 {
                let x = (i64::from(site.x) + dx).rem_euclid(5) as u32;
                for y in 2..=3 {
                    sum += a_at(x, y, z as u32);
                    n += 1;
                    sat += usize::from(y == 2 && (x == 0 || x == 3));
                }
            }
        }
        seen_sat += sat;
        let mean = sum / n as f64;
        let want_mu = off.species(TURF).moisture_at(mean);
        let top_only = {
            let (mut s, mut k) = (0.0, 0);
            for dz in -1i64..=1 {
                let z = i64::from(site.z) + dz;
                if (0..3).contains(&z) {
                    for dx in -1i64..=1 {
                        s += a_at((i64::from(site.x) + dx).rem_euclid(5) as u32, 3, z as u32);
                        k += 1;
                    }
                }
            }
            off.species(TURF).moisture_at(s / f64::from(k))
        };
        assert!(want_mu > 2.0 * top_only, "fixture: the box ({want_mu}) must read far wetter than the top cells ({top_only})");
        side_by_side(&w, off.clone(), on.clone(), site, 2, |_, _| {}, |k, st, s| {
            stressed += usize::from(st.aeration_stress > 0.0);
            assert!(close(st.moisture, want_mu, 1e-9), "{site:?} step {k}: the stand's μ {} against the box by hand {want_mu}", st.moisture);
            assert!(close(s.moisture, st.moisture, 1e-9), "{site:?} step {k}: field μ {} against the stand's {}", s.moisture, st.moisture);
            assert!(
                close(s.aeration_stress, st.aeration_stress, 1e-9),
                "{site:?} step {k}: field aeration stress {} against the stand's {}",
                s.aeration_stress,
                st.aeration_stress
            );
        });
    }
    assert!(seen_sat > 0, "fixture: no saturated cell in any box");
    assert!(stressed > 0, "fixture: the saturated cells never stressed the stand: the share went untested");
}

/// The turf curing: dry below 0.4, awake at 0.6, curing after 2.5 plant steps (on the third
/// dry step), no `cure_cover` (between the two points the clock resets), no death while
/// dormant, no transpiration (the water never moves, so each step reads the same box).
fn cure_config(field: bool) -> FloraConfig {
    let mut c = drink_config(field);
    let t = c.species_mut(TURF);
    t.cure_water = 0.4;
    t.cure_resume_water = 0.6;
    t.cure_after_s = 2.5 * DT;
    t.cure_max_s = 0.0;
    t.cure_cover = 0.0;
    t.cure_shed = 0.5;
    t.transpiration_m3_per_s = 0.0;
    c
}

/// The plant step each of the stand and the field cell first shows `cured == want` on, over
/// `steps` steps, from the state `prepare` leaves.
fn cure_steps(top: f64, under: f64, start_cured: bool, steps: usize) -> (Option<usize>, Option<usize>) {
    let w = slab(|_, y, _| if y == 3 { top } else { under });
    let site = Site { x: 2, y: 3, z: 1 };
    let want = !start_cured;
    let (mut st_at, mut f_at) = (None, None);
    side_by_side(
        &w,
        cure_config(false),
        cure_config(true),
        site,
        steps,
        |stand, field| {
            if start_cured {
                stand.stands[0].cured = true;
                stand.stands[0].dry_s = 0.0;
                let s = field.field.cells.iter_mut().find(|c| c.site == site).and_then(|c| c.stocks.iter_mut().find(|s| s.species == TURF));
                let s = s.expect("the field stock");
                s.cured = true;
                s.dry_s = 0.0;
            }
        },
        |k, st, s| {
            if st.cured == want && st_at.is_none() {
                st_at = Some(k);
            }
            if s.cured == want && f_at.is_none() {
                f_at = Some(k);
            }
        },
    );
    (st_at, f_at)
}

/// **The cure and wake clocks follow the root box, not the top cell** (GROUNDCOVER-PARITY
/// (2), plan §3.3.9). Four slabs, the field cell beside a stand on its own copy, six steps:
/// - top dry (0.1), under wet (0.9): the box's mean 0.5 is above the cure point, so
///   neither cures (the top cell alone would cure on the third step);
/// - top wet (0.7), under dry (0.0): the mean 0.35 is under it, so both cure, on the same
///   step, the third (the top cell alone would never cure);
/// - dormant, top 0.3, under 1.0: the mean 0.65 reaches the resume point, so both wake on
///   the first step (the top cell alone would sleep on);
/// - dormant, top 0.9, under 0.1: the mean 0.5 is short of it, so neither wakes (the top
///   cell alone would wake at once).
///
/// Catches: the field's clock on the top soil cell (cures early under a dried crust, wakes
/// in one sweep at the first wetting); a clock ticking at another rate than a stand's.
#[test]
fn cure_and_wake_follow_the_root_box_not_the_top_cell() {
    assert_eq!(cure_steps(0.1, 0.9, false, 6), (None, None), "a dry crust over wet soil cures neither");
    assert_eq!(cure_steps(0.7, 0.0, false, 6), (Some(3), Some(3)), "a wet crust over dry soil cures both on the third step");
    assert_eq!(cure_steps(0.3, 1.0, true, 6), (Some(1), Some(1)), "wet soil under a dry crust wakes both at once");
    assert_eq!(cure_steps(0.9, 0.1, true, 6), (None, None), "a wet crust over dry soil wakes neither");
}

// ------------------------------------------------------------------ the reach span

/// **No layer disc of a stand of a cover species is wider than its `reach_span`, at any
/// wood** (the bound every field consumer's neighbourhood walk relies on: a cell outside it
/// is never asked the disc question). Over 200 seeded random cover configs — crown radii
/// either end bigger, one to three foliage layers of random radius and band, a trunk too —
/// and woods from `alive_min` to `wood_max` (both ends included), `floor` of every foliage
/// layer's `radius_v` is at most [`reach_span`]; and some case reaches it exactly (the
/// bound is not loose by a cell). [`field_reach_span`] is the largest over the field's
/// species, and 0 with the switch off whatever the crowns.
///
/// Catches: a span from the crown radius at `wood_max` alone (a shrinking crown, radius
/// bigger at the seedling end, reaches past it); a span from only the first layer; the
/// switch-off span not zero (every field walk would then scan neighbourhoods for nothing).
///
/// [`reach_span`]: crate::reach_span
/// [`field_reach_span`]: crate::field_reach_span
#[test]
fn reach_span_bounds_every_layer_disc_of_a_cover_at_any_wood() {
    let mut rng = Rng(0x0dd_ba11_cafe);
    let mut exact = 0usize;
    for case in 0..200 {
        let mut c = FloraConfig { groundcover_field: true, voxel_m: 0.25, ..FloraConfig::default() };
        for s in COVERS {
            let sc = c.species_mut(s);
            sc.crown_radius_m = [0.05 + 0.9 * rng.unit(), 0.05 + 0.9 * rng.unit()];
            let stage = |rng: &mut Rng| {
                let n = 1 + rng.below(3) as usize;
                let mut layers = vec![SpeciesConfig::trunk_layer([0.0, 0.3], 0.2 + rng.unit(), 0.5)];
                for k in 0..n {
                    let lo = k as f64 / n as f64;
                    layers.push(SpeciesConfig::foliage_layer([lo, lo + 1.0 / n as f64], 0.2 + rng.unit(), 1.0 / n as f64, 0.3));
                }
                layers
            };
            sc.profile = SpeciesConfig::one_stage(stage(&mut rng));
            // Half the cases: a capped seedling stage before it, with its own layers.
            if rng.below(2) == 0 {
                let first = crate::Profile { wood_fraction_max: 0.3, height_m_max: Some(0.1), layers: stage(&mut rng) };
                sc.profile.insert(0, first);
            }
        }
        let mut widest = 0i64;
        for s in COVERS {
            let span = crate::reach_span(&c, s);
            let sc = c.species(s);
            widest = widest.max(span);
            let mut hit = false;
            for k in 0..=20 {
                let wood = sc.alive_min + (sc.wood_max - sc.alive_min) * f64::from(k) / 20.0;
                let stand = crate::Stand { species: s, wood, foliage: sc.alpha * wood, ..crate::seeds::newborn_stand(&c, Site { x: 0, y: 1, z: 0 }, s) };
                for l in crate::layer_iter(&c, &stand, c.voxel_m).filter(|l| l.kind.bears_foliage()) {
                    let fl = l.radius_v.floor() as i64;
                    assert!(fl <= span, "case {case} {s:?} wood {wood}: a layer disc of radius {} past the span {span}", l.radius_v);
                    hit |= fl == span;
                }
            }
            exact += usize::from(hit);
        }
        assert_eq!(crate::field_reach_span(&c), widest, "case {case}: the field's span is its widest species'");
        assert_eq!(crate::field_reach_span(&FloraConfig { groundcover_field: false, ..c.clone() }), 0, "case {case}: switch off");
    }
    assert!(exact > 300, "the span was reached exactly by only {exact} of 600 species: a loose bound would pass unnoticed");
}

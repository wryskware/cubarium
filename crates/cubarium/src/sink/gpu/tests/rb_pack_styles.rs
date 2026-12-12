//! RB-PACK-3-STYLES: the change-only pack against the full one with plant colour swaps
//! fading (`[light] colour_fade_s`, `StyleFades`). The other RB-PACK contracts pack with the
//! fades off; World 5's oracle packs with them on and found the change-only pack drawing a
//! swap's blend a pack apart from the full one.
#![forbid(unsafe_code)]

use super::super::*;
use cubarium_voxel::{World, water};
use cubarium_voxel_flora::{CrownCache, Stand};
use std::time::{Duration, Instant};

const FADE_S: f32 = 4.0;

fn small() -> Config {
    Config {
        width: 32,
        height: 20,
        depth: 10,
        voxel_m: 0.125,
        seed: 0x5242,
        initial_aquifer_head_m: 0.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        ..Config::default()
    }
}

fn bed(c: &Config) -> World {
    let mut mat = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            mat[c.index(i64::from(x), 0, z)] = Material::Bedrock;
            for y in 1..=9 {
                mat[c.index(i64::from(x), y, z)] = Material::Soil;
            }
        }
    }
    let mut w = World::from_terrain(c.clone(), mat).unwrap();
    water::begin(&mut w);
    w
}

fn flora(w: &World, at: &[(i64, u32, Species)]) -> Flora {
    let mut f = Flora::new(FloraConfig::default());
    for &(x, z, species) in at {
        let wood = f.config().species(species).wood_max * 0.8;
        assert!(f.apply(w, FloraCommand::Seed { x, z, species, wood }), "fixture: seeded");
    }
    f
}

fn view<'a>(f: &'a Flora, stands: &'a [Stand]) -> FloraView<'a> {
    FloraView { stands: stands.into(), crowns: CrownCache::none(), ..f.view() }
}

fn packer(c: &Config, whole: bool, room: Option<usize>) -> Side {
    let mut cfg = VoxelConfig {
        sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
        lighting: Lighting::Lit,
        foliage_fade_s: 0.0,
        ..VoxelConfig::default()
    };
    cfg.light.volumetric = false;
    cfg.light.colour_fade_s = FADE_S;
    cfg.light.emit_fade_s = 0.0;
    cfg.plants.turn = false;
    cfg.figures.plants = PlantDraw::Models;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
    let params = params_of(&cfg, proj, true);
    let mut p = Packer::new(&params, Some(models(c)), false, SpeciesFaces::default(), Emission { colour_fade_s: FADE_S, ..Emission::OFF });
    p.configure(&cfg, &params);
    p.light.as_mut().unwrap().bake = false;
    p.style_room_cap = room;
    if whole {
        p = p.full_only();
    }
    Side { packer: p, planes: Planes::junk(&params), owed: BrickOwed::new(c.width, c.height, c.depth), carried: Carried::default() }
}

struct Pair {
    delta: Side,
    whole: Side,
    clock: Instant,
}

impl Pair {
    fn new(c: &Config, room: Option<usize>) -> Pair {
        Pair { delta: packer(c, false, room), whole: packer(c, true, room), clock: Instant::now() }
    }

    /// Both packs at presenter time `now` (seconds), then every texel compared.
    fn pack(&mut self, w: &World, f: FloraView<'_>, a: &Fauna, now: f64, what: &str) {
        for s in [&mut self.delta, &mut self.whole] {
            s.packer.set_film_now(Some(self.clock + Duration::from_secs_f64(now)));
            s.packer.prepare_with(&w.view(), f, a.view(), now, Hint::default());
            let mut write = [true; SLOW_PLANES];
            for k in [PLANE_SKY, PLANE_CANOPY, PLANE_GLOW] {
                write[k] = false;
            }
            let mut key = 0;
            let out = s.planes.staging(write, &mut s.owed, &mut s.carried, &mut key);
            let c = w.config();
            s.packer.fill_with(&w.view(), c.width, c.height, c.depth, out, Hint::default());
        }
        same_texels(&self.whole.packer, &self.delta.packer, what, false);
    }
}

fn wet(stands: &mut [Stand], moisture: f64) {
    for s in stands {
        s.moisture = moisture;
    }
}

/// A plant whose cells are part way through a swap goes, and comes back with the colours the
/// swap was headed for: the cells draw them at once, the swap having ended with its cells.
#[test]
fn a_swap_whose_plant_goes_and_comes_back_ends_with_its_cells() {
    let c = small();
    let w = bed(&c);
    let f = flora(&w, &[(6, 3, Species::Bloomcrown), (23, 3, Species::Umbrellafrond)]);
    let a = Fauna::new(FaunaConfig::default());
    let mut pair = Pair::new(&c, None);
    let mut stands = f.view().stands.to_vec();
    wet(&mut stands, 1.0);
    pair.pack(&w, view(&f, &stands), &a, 0.0, "wet");
    stands[0].moisture = 0.0;
    pair.pack(&w, view(&f, &stands), &a, 1.0, "the first wilts");
    assert!(!pair.delta.packer.style_fades.is_empty(), "fixture: the wilt began a swap");
    for k in 0..8 {
        pair.pack(&w, view(&f, &stands[1..]), &a, 1.25 + 0.25 * f64::from(k), "the first gone mid-swap");
    }
    assert!(pair.delta.packer.style_fades.is_empty(), "fixture: the first's cells are gone, ghosts and all");
    pair.pack(&w, view(&f, &stands), &a, 3.5, "the first back, wilted");
    pair.pack(&w, view(&f, &stands), &a, 3.75, "a pack on");
}

/// Two plants wilt in one pack with room for one swap to start: the same one starts in both
/// packs, the other waiting, whatever order the change-only pack marked their cells in.
/// The plants' sites run in the other order from their texels (`x` first against `z` first).
#[test]
fn swaps_short_of_room_start_in_the_full_packs_order() {
    let c = small();
    let w = bed(&c);
    let f = flora(
        &w,
        &[(6, 8, Species::Bloomcrown), (14, 5, Species::Springturf), (23, 1, Species::Umbrellafrond), (28, 6, Species::Bloomcrown)],
    );
    let a = Fauna::new(FaunaConfig::default());
    let mut pair = Pair::new(&c, Some(2));
    let mut stands = f.view().stands.to_vec();
    wet(&mut stands, 1.0);
    pair.pack(&w, view(&f, &stands), &a, 0.0, "wet");
    wet(&mut stands, 0.0);
    pair.pack(&w, view(&f, &stands), &a, 1.0, "both wilt");
    let fades = &pair.whole.packer.style_fades;
    assert!(!fades.is_empty(), "fixture: a swap started");
    assert!(fades.cells().any(|c| fades.waiting(c)), "fixture: a swap waits for room");
    for k in 2..36 {
        pair.pack(&w, view(&f, &stands), &a, f64::from(k), "swaps under way");
    }
}

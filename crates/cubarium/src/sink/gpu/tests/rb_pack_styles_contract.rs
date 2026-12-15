//! Independent colour-swap contracts: scarce room, disappearance, and ghosts.
//! Compare colours through each pack's own style slots; slot numbers may differ.
#![forbid(unsafe_code)]

use super::super::*;
use crate::voxel::model::{ModelCell, PlantModel, PlantStep, Tag};
use crate::voxel::stand::Style;
use cubarium_gpu::plants::PlantList;
use cubarium_voxel_flora::{CrownCache, Stand};
use proptest::{
    prelude::*,
    test_runner::{Config as PropConfig, RngSeed, TestRunner},
};

const FADE: f32 = 4.0;

fn fixture() -> (Config, World, Flora, Fauna) {
    let c = Config {
        width: 24,
        height: 16,
        depth: 5,
        ..Config::default()
    };
    let mut terrain = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            terrain[c.index(i64::from(x), 0, z)] = Material::Bedrock;
            for y in 1..=3 {
                terrain[c.index(i64::from(x), y, z)] = Material::Soil;
            }
        }
    }
    let w = World::from_terrain(c.clone(), terrain).unwrap();
    let mut f = Flora::new(FloraConfig::default());
    // Seed order opposes texture order, and each species needs a distinct blend.
    for (x, sp) in [
        (19, Species::Springturf),
        (12, Species::Umbrellafrond),
        (5, Species::Bloomcrown),
    ] {
        let wood = f.config().species(sp).wood_max * 0.5;
        assert!(f.apply(
            &w,
            FloraCommand::Seed {
                x,
                z: 2,
                species: sp,
                wood
            }
        ));
    }
    (c, w, f, Fauna::new(FaunaConfig::default()))
}

fn library() -> Arc<ModelLibrary> {
    let mut lib = ModelLibrary::default();
    for sp in [
        Species::Springturf,
        Species::Umbrellafrond,
        Species::Bloomcrown,
    ] {
        lib.insert_plant(
            sp,
            PlantModel {
                steps: vec![PlantStep {
                    height_m: 0.5,
                    radius_m: 0.1,
                    variants: vec![vec![ModelCell {
                        offset: [0, 0, 0],
                        material: 3,
                        tag: Tag::Foliage(0),
                    }]],
                    states: vec![],
                }],
                states: vec![],
                ..PlantModel::default()
            },
        );
    }
    Arc::new(lib)
}

struct Pair {
    delta: Side,
    whole: Side,
    epoch: Instant,
    tick: u64,
}

impl Pair {
    fn new(c: &Config, cap: usize, ghosts: bool) -> Self {
        let mut cfg = VoxelConfig {
            sim: cubarium_session::SimParams {
                world: c.clone(),
                ..Default::default()
            },
            lighting: Lighting::Flat,
            foliage_fade_s: if ghosts { 12.0 } else { 0.0 },
            ..VoxelConfig::default()
        };
        cfg.light.colour_fade_s = FADE;
        cfg.light.emit_fade_s = 0.0;
        cfg.plants.turn = false;
        cfg.plants.grow_s = 12.0;
        cfg.plants.jitter = 0.0;
        cfg.plants.light_by_size = ghosts;
        cfg.figures.plants = PlantDraw::Models;
        let proj =
            Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
        let params = params_of(&cfg, proj, true);
        let lib = library();
        let side = |whole| {
            let mut p = Packer::new(
                &params,
                Some(lib.clone()),
                false,
                SpeciesFaces::default(),
                Emission::of(&cfg),
            );
            p.configure(&cfg, &params);
            p.style_room_cap = Some(cap);
            if whole {
                p = p.full_only();
            }
            Side {
                packer: p,
                planes: Planes::junk(&params),
                owed: BrickOwed::new(c.width, c.height, c.depth),
                carried: Carried::default(),
            }
        };
        Self {
            delta: side(false),
            whole: side(true),
            epoch: Instant::now(),
            tick: 0,
        }
    }

    fn pack(&mut self, w: &World, f: &Flora, stands: &[Stand], a: &Fauna, now: f64, reverse: bool) {
        let mut v = w.view();
        v.tick = self.tick;
        let fv = FloraView {
            stands: stands.into(),
            tick: self.tick,
            crowns: CrownCache::none(),
            ..f.view()
        };
        for (is_delta, s) in [(true, &mut self.delta), (false, &mut self.whole)] {
            s.packer
                .set_film_now(Some(self.epoch + Duration::from_secs_f64(now)));
            s.packer
                .prepare_with(&v, fv, a.view(), now, Hint::default());
            if is_delta && reverse {
                // A dirty journal may mark these cells in any order. This prefix is
                // consumed before the stands' own dirty marks, which deduplicate it.
                let mut cells: Vec<_> = s
                    .packer
                    .stands
                    .cells()
                    .map(|(x, y, z)| {
                        VoxelStaging::index(v.config.width, v.config.height, x, y, z) as u32
                    })
                    .collect();
                cells.sort_unstable_by(|a, b| b.cmp(a));
                assert!(
                    cells.windows(2).any(|c| c[0] > c[1]),
                    "fixture: reverse marks"
                );
                s.packer.delta.terrain_cells.extend(cells);
            }
            let mut key = 0;
            let mut list = PlantList::default();
            let mut out =
                s.planes
                    .staging([true; SLOW_PLANES], &mut s.owed, &mut s.carried, &mut key);
            out.plants = Some(&mut list);
            s.packer.fill_with(
                &v,
                v.config.width,
                v.config.height,
                v.config.depth,
                out,
                Hint::default(),
            );
        }
        self.tick += 1;
    }

    fn same(&self, now: f64) {
        assert_eq!(
            self.delta.packer.master().len(),
            self.whole.packer.master().len()
        );
        for i in 0..self.delta.packer.master().len() {
            assert_eq!(
                self.delta.packer.resolved(i),
                self.whole.packer.resolved(i),
                "t={now}, texel {i}"
            );
            let d = &self.delta;
            let w = &self.whole;
            if d.packer.delta.is_keyed(i) {
                assert_eq!(
                    d.planes.styles[d.packer.master()[i].style() as usize],
                    w.planes.styles[w.packer.master()[i].style() as usize],
                    "t={now}, uploaded style at {i}"
                );
            }
        }
    }
}

fn wet(stands: &mut [Stand], moisture: f64) {
    for s in stands {
        s.moisture = moisture;
    }
}

fn cells(p: &Packer) -> Vec<u32> {
    p.master()
        .iter()
        .enumerate()
        .filter_map(|(i, t)| is_plant(t).then_some(i as u32))
        .collect()
}

fn colour(p: &Packer, i: u32) -> Style {
    p.held_key(i as usize).expect("a styled plant cell").0
}

fn midpoint(got: Style, a: Style, b: Style) {
    for ((got, a), b) in [got.wood, got.crown, got.heart]
        .into_iter()
        .zip([a.wood, a.crown, a.heart])
        .zip([b.wood, b.crown, b.heart])
    {
        for k in 0..3 {
            assert!(
                (got[k] - (a[k] + b[k]) * 0.5).abs() < 1e-6,
                "halfway colour channel"
            );
        }
    }
}

#[test]
fn scarce_swaps_ignore_reverse_dirty_marks() {
    let (c, w, f, a) = fixture();
    let mut stands = f.view().stands.to_vec();
    wet(&mut stands, 1.0);
    let mut p = Pair::new(&c, 2, false);
    p.pack(&w, &f, &stands, &a, 0.0, false);
    p.same(0.0);
    wet(&mut stands, 0.0);
    for t in 1..=16 {
        p.pack(&w, &f, &stands, &a, f64::from(t), true);
        p.same(f64::from(t));
        if t == 1 {
            let drawn = cells(&p.delta.packer);
            assert_eq!(drawn.len(), 3, "one voxel per stand");
            assert!(
                p.delta.packer.style_fades.fading(drawn[0]),
                "texture-first swap starts"
            );
            assert!(
                drawn[1..]
                    .iter()
                    .all(|&i| p.delta.packer.style_fades.waiting(i)),
                "other swaps really wait"
            );
        }
    }
    assert!(
        p.delta.packer.style_fades.cells().next().is_none(),
        "queued swaps eventually finish"
    );
}

#[test]
fn removed_swap_ends_and_return_draws_target() {
    let (c, w, f, a) = fixture();
    let mut stands = [f.view().stands[0]];
    wet(&mut stands, 1.0);
    let mut p = Pair::new(&c, 2, false);
    p.pack(&w, &f, &stands, &a, 0.0, false);
    let i = cells(&p.delta.packer)[0];
    wet(&mut stands, 0.0);
    p.pack(&w, &f, &stands, &a, 1.0, false);
    p.pack(&w, &f, &stands, &a, 2.0, false);
    p.same(2.0);
    assert!(p.delta.packer.style_fades.fading(i));
    p.pack(&w, &f, &[], &a, 2.5, false);
    p.same(2.5);
    for packer in [&p.delta.packer, &p.whole.packer] {
        assert!(!is_plant(&packer.master()[i as usize]));
        assert!(
            !packer.style_fades.cells().any(|cell| cell == i),
            "a vanished cell ends its swap"
        );
    }
    p.pack(&w, &f, &stands, &a, 3.0, false);
    p.same(3.0);
    let mut fresh = Pair::new(&c, 2, false);
    fresh.pack(&w, &f, &stands, &a, 0.0, false);
    for packer in [&p.delta.packer, &p.whole.packer] {
        assert_eq!(
            colour(packer, i),
            colour(&fresh.whole.packer, i),
            "return has target colours immediately"
        );
        assert!(!packer.style_fades.fading(i));
    }
}

#[test]
fn removed_swap_releases_room_for_another_stand() {
    let (c, w, f, a) = fixture();
    let mut stands = f.view().stands.range(..2).copied().collect::<Vec<_>>();
    wet(&mut stands, 1.0);
    let mut p = Pair::new(&c, 2, false);
    p.pack(&w, &f, &stands, &a, 0.0, false);
    stands[0].moisture = 0.0;
    p.pack(&w, &f, &stands, &a, 1.0, false);
    p.same(1.0);
    assert!(
        !p.whole.packer.style_fades.is_empty(),
        "first swap occupies room"
    );
    let mut remaining = stands[1..].to_vec();
    p.pack(&w, &f, &remaining, &a, 1.5, false);
    // The next pack's room calculation must see that the removed swap is gone.
    remaining[0].moisture = 0.0;
    p.pack(&w, &f, &remaining, &a, 2.0, false);
    p.same(2.0);
    let i = cells(&p.delta.packer)[0];
    for packer in [&p.delta.packer, &p.whole.packer] {
        assert!(
            packer.style_fades.fading(i),
            "a different stand can start without waiting for the removed swap"
        );
        assert!(!packer.style_fades.waiting(i));
    }
    p.pack(&w, &f, &remaining, &a, 3.0, false);
    p.same(3.0);
}

#[test]
fn ghost_swap_uses_its_last_drawn_colour() {
    let (c, w, f, a) = fixture();
    let mut stands = [f.view().stands[0]];
    wet(&mut stands, 1.0);
    let mut p = Pair::new(&c, 2, true);
    p.pack(&w, &f, &stands, &a, 0.0, false);
    let i = cells(&p.delta.packer)[0];
    let wet_colour = colour(&p.delta.packer, i);
    wet(&mut stands, 0.0);
    let mut fresh = Pair::new(&c, 2, false);
    fresh.pack(&w, &f, &stands, &a, 0.0, false);
    let dry_colour = colour(&fresh.whole.packer, i);
    assert_ne!(wet_colour, dry_colour, "fixture: visibly different targets");
    p.pack(&w, &f, &stands, &a, 1.0, false);
    // The cell leaves while its wet-to-dry swap is active. Its ghost retains
    // the departure colour; scarce room lets the current swap finish first.
    for t in 2..=8 {
        p.pack(&w, &f, &[], &a, f64::from(t), false);
        assert!(
            p.delta.packer.plants.as_ref().unwrap().ghost(i).is_some(),
            "fixture: real shrinking ghost"
        );
        p.same(f64::from(t));
        if t == 5 || t == 6 {
            assert_eq!(
                colour(&p.delta.packer, i),
                dry_colour,
                "ghost finishes the first swap, then starts from that drawn colour"
            );
        }
    }
    midpoint(colour(&p.delta.packer, i), dry_colour, wet_colour);
    assert!(
        p.whole.packer.style_fades.fading(i),
        "ghost really began a second swap"
    );
}

#[test]
fn random_stand_changes_match_full_with_scarce_room() {
    let strategy = prop::collection::vec((0usize..3, 0u8..5, any::<bool>(), any::<bool>()), 1..17);
    let mut runner = TestRunner::new(PropConfig {
        cases: 24,
        rng_seed: RngSeed::Fixed(0x7262_7374_796c_6573),
        failure_persistence: None,
        max_shrink_iters: 32,
        ..PropConfig::default()
    });
    runner
        .run(&strategy, |steps| {
            let (c, w, f, a) = fixture();
            let mut stands = f.view().stands.to_vec();
            wet(&mut stands, 1.0);
            let mut present = [true; 3];
            let mut p = Pair::new(&c, 2, false);
            p.pack(&w, &f, &stands, &a, 0.0, false);
            p.same(0.0);
            for (step, (slot, moisture, visible, reverse)) in steps.into_iter().enumerate() {
                stands[slot].moisture = f64::from(moisture) / 4.0;
                present[slot] = visible;
                let active: Vec<_> = stands
                    .iter()
                    .zip(present)
                    .filter_map(|(&s, on)| on.then_some(s))
                    .collect();
                let now = (step + 1) as f64 * 0.5;
                // Reverse input order independently of which stand changed.
                let mut active = active;
                if reverse {
                    active.reverse();
                }
                p.pack(&w, &f, &active, &a, now, false);
                p.same(now);
            }
            Ok(())
        })
        .unwrap();
}

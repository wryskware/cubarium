//! Receiver-plane depths worked from the fixture geometry. The only reference for
//! an occupied ray is the intersection of that ray with the specified caster.
use super::*;
use super::super::life_feed::instance;
use crate::wgpu_backend::life_feed::{BIT_ALIVE, KeyLayout, LifeFeed, LifeTiming, LifeWind, ShapeCell, ShapeLib, SPECIES_SHIFT};
use crate::wgpu_backend::render_core::{SunPath, TerrainChange};

fn cached(filtered: bool) -> CoreLook {
    CoreLook { sun: SunPath::Cached { include_ground: false, filtered }, ..CoreLook::app() }
}

struct Field {
    rig: Rig,
    core: RenderCore,
    feed: LifeFeed,
    shape: u32,
    empty: u32,
    lib: ShapeLib,
    floor: Scene,
    view: CoreView,
}

impl Field {
    fn new(torus: bool, cells: &[[i32; 3]]) -> Self {
        let p = VoxelParams { wrap_z: torus, plants: Some(crate::plants::PlantMotion {
            feed_life: true, ..Default::default()
        }), ..params() };
        let mut rig = rig_with_params(p).expect("device required for shadow depths");
        let floor = Scene::empty().floor();
        rig.load(&floor);
        let mut core = rig.core();
        core.sync_meshes(&rig.gpu, &rig.r, &floor.cells).unwrap();
        let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
        let cells: Vec<_> = cells.iter().map(|&offset| ShapeCell { offset, tag: 0, material: 1, rank: 0 }).collect();
        let shape = lib.push(&cells, 0, None).unwrap();
        let empty = lib.push(&[], 0, None).unwrap();
        let feed = LifeFeed::new(&rig.gpu, (W,H,D), torus, &lib).unwrap();
        let view = two_views([20., G, 12.], 40.)[0].1;
        Self { rig, core, feed, shape, empty, lib, floor, view }
    }

    fn publish(&mut self, look: CoreLook, clock: f32) {
        let mut enc = self.rig.gpu.encoder("plant publication");
        self.feed.record_expand(&self.rig.gpu, &mut enc, None).unwrap();
        let wind = LifeWind { breeze: Default::default(), seconds: f64::from(clock), rain: [0.;3] };
        let draw = self.feed.record_draw(&self.rig.gpu, &mut enc, clock, &wind, &[1.;20]).unwrap();
        self.rig.gpu.queue.submit([enc.finish()]);
        self.core.set_life_draw(Some(draw));
        self.core.sync_shadow_feed(&self.feed, look);
    }

    fn frame(&mut self, look: CoreLook) {
        self.rig.shot(&mut self.core, &self.view, look);
    }

    fn settle(&mut self, look: CoreLook, limit: usize) -> usize {
        for frame in 1..=limit {
            self.frame(look);
            if !self.core.shadow_work_pending() { return frame; }
        }
        panic!("still owes visible shadows after {limit} frames");
    }

    fn depths(&self, plants_only: bool) -> Depths {
        let tex = if plants_only {
            self.core.shadow_cache.as_ref().unwrap().plant_depth().0
        } else {
            &self.core.fine_sun.map
        };
        Depths { side: tex.width() as usize, bytes: read_raw(&self.rig.gpu, tex, 2) }
    }
}

struct Depths { side: usize, bytes: Vec<u8> }

impl Depths {
    // All fixtures with nonzero z shear are tori. Ring fixtures use zero z shear.
    fn at(&self, x: f32, z: f32) -> f32 {
        let pixel = |q: f32, period: u32| (q.rem_euclid(period as f32) * self.side as f32 / period as f32) as usize;
        let i = 2 * (pixel(z,D) * self.side + pixel(x,W));
        f32::from(u16::from_le_bytes([self.bytes[i],self.bytes[i+1]])) * H as f32 / 65535.
    }

    fn expect(&self, x: f32, z: f32, y: f32) {
        let got = self.at(x,z);
        assert!((got-y).abs() <= H as f32 / 65535., "ground-plane ({x}, {z}): expected height {y}, got {got}");
    }
}

// A pair of top faces at heights 10 and 6 projects onto the same unit square
// for slope +1/2. One lies in the next vertical source page. The lower face
// must emerge after deletion, even if already indexed into the back map.
#[test]
fn overlap_removed_during_turn_at_both_seams() {
    for torus in [false,true] {
        let mut f = Field::new(torus, &[[0;3]]);
        let z = |v| if torus { v } else { 9 };
        let b = if torus { 0.5 } else { 0. };
        set_sun(&mut f.rig, [0.5,1.,b]);
        let look = CoreLook { shadow_tiles_per_frame: 1, shadow_index_pages_per_frame: 1, shadow_tile_texels: 512, ..cached(false) };
        let lower = instance(0,f.shape,(1,5,z(1)));
        let upper = instance(1,f.shape,(3,9,z(3)));
        f.feed.upsert(&[lower,upper]);
        f.publish(look,1.);
        // On the next lap the high face projects to (-1.5,-1.5) on the torus.
        let old_z = z(3) as f32 + 0.5 - 10.*b;
        f.settle(look,18);
        f.depths(true).expect(-1.5,old_z,10.);
        set_sun(&mut f.rig, [-0.5,1.,-b]);
        f.frame(look);
        assert!(f.core.shadow_work_pending(), "two pages cannot be indexed in one frame");
        f.feed.remove(&[1]);
        f.publish(look,1.);
        let mut swapped = false;
        for _ in 0..19 {
            f.frame(look);
            let depth = f.depths(true);
            if f.core.shadow_cache.as_ref().unwrap().plant_depth().1 < 0. {
                depth.expect(4.5,z(1) as f32 + 0.5 + 6.*b,6.);
                depth.expect(8.5,z(3) as f32 + 0.5 + 10.*b,0.);
                depth.expect(-1.5,old_z,0.);
                swapped = true;
                break;
            }
            let remaining = depth.at(-1.5,old_z);
            assert!(remaining < 6.001, "deleted upper caster still at {remaining}");
        }
        assert!(swapped, "new projection never became available");
        // Same-size world at a different hour, with none of the old stands.
        f.feed = LifeFeed::new(&f.rig.gpu,(W,H,D),torus,&f.lib).unwrap();
        f.publish(look,1.);
        set_sun(&mut f.rig,[0.,1.,0.]);
        f.settle(look,18);
        assert!(f.depths(true).bytes.iter().all(|&b| b == 0));
        f.rig.no_errors();
    }
}

// The last sun supplied is the first one again. A paused presenter is entitled
// to stop the first time the renderer says it owes no more work.
#[test]
fn last_hour_wins_when_two_jumps_interrupt_a_reprojection() {
    let mut f = Field::new(false, &[[0;3]]);
    let look = CoreLook { shadow_tiles_per_frame: 1, shadow_tile_texels: 512, ..cached(false) };
    set_sun(&mut f.rig,[0.5,1.,0.]);
    f.feed.upsert(&[instance(0,f.shape,(2,9,9))]);
    f.publish(look,1.);
    f.settle(look,17);
    set_sun(&mut f.rig,[-0.5,1.,0.]);
    f.frame(look);
    assert!(f.core.shadow_work_pending());
    set_sun(&mut f.rig,[0.5,1.,0.]);
    f.settle(look,34);
    let last = f.depths(true);
    last.expect(-2.5,9.5,10.);
    last.expect(7.5,9.5,0.);
}

#[test]
fn mask_filters_individual_species_in_a_shared_page_and_cover_receives() {
    let mut f = Field::new(false, &[[0;3]]);
    let look = CoreLook { shadow_ground_mask: 1<<2, ..cached(false) };
    set_sun(&mut f.rig,[0.5,1.,0.]);
    // At y=3 the sun ray from the centre of the cover reaches the top
    // of the wood at y=9, three voxels east. Both anchors are distinct.
    let mut cover = instance(0,f.shape,(12,2,10));
    cover.bits = BIT_ALIVE | (2 << SPECIES_SHIFT);
    let witness = instance(1,f.shape,(15,2,12));
    let blocker = instance(2,f.shape,(15,8,10));
    f.feed.upsert(&[cover,witness]);
    f.publish(look,1.);
    f.settle(look,33);
    let depths = f.depths(true);
    depths.expect(11.,10.5,0.);
    depths.expect(14.,12.5,3.);
    f.view = two_views([12.5,3.,10.5],4.)[0].1;
    let px = pix(&f.view,[12.5,3.,10.5]).unwrap();
    let bare = f.rig.shot(&mut f.core,&f.view,look);
    assert_eq!(kind(bare.surface[px]),2,"test pixel must identify the plant");
    f.feed.upsert(&[blocker]);
    f.publish(look,1.);
    f.settle(look,33);
    let shaded = f.rig.shot(&mut f.core,&f.view,look);
    assert!(lum(&shaded,px) < lum(&bare,px), "masked cover lost the tree's shadow");
    f.rig.no_errors();
}

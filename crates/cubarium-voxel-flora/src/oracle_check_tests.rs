//! **ORACLE-CHECK: the crowns' splice oracle compares what readers read.**
//!
//! A consumer's bite of mycelium ([`Flora::take_mycelium`]) moves a glowcap's wood between
//! plant steps without a splice, so its cached crown keeps the wood it was read at until a
//! step or a command next reads that stand. Readers never see that crown:
//! [`FloraView::cached_crown`] hands out only a crown that still matches its stand, and the
//! reach index (kept with the crown) can only list the stand at more columns than its crown
//! reaches now, which every reader filters by the crown's own layers. What must hold after a
//! spliced refresh: [`Flora::crowns_rebuild_diff`] is `None` with such a crown in the cache,
//! and `Some` where a reader would read something a rebuild does not give (a footprint
//! narrower than the crown that matches its stand).

use cubarium_voxel::{Command as WorldCommand, Config, Material, World};

use crate::spread::{Active, StandEdits};
use crate::{Flora, FloraConfig, Site, Species, study};

const TREE: Site = Site { x: 6, y: 2, z: 6 };
const CAP: Site = Site { x: 9, y: 2, z: 6 };

/// A soil floor with a bloomcrown and a glowcap (no foliage: its mycelium is edible).
fn fixture() -> (World, Flora) {
    let mut world = World::empty(Config { width: 16, depth: 12, height: 16, voxel_m: 0.25, seed: 3, ..Config::default() });
    for site in [TREE, CAP] {
        world.apply(WorldCommand::SetMaterial { x: i64::from(site.x), y: site.y, z: site.z, material: Material::Soil });
    }
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..FloraConfig::default() });
    for (site, species) in [(TREE, Species::Bloomcrown), (CAP, Species::Glowcap)] {
        let mut s = study::start_stand(&flora.config, species, study::Start::Adult);
        s.site = site;
        s.id = u64::from(site.x);
        if species == Species::Glowcap {
            s.foliage = 0.0;
            s.layer_stock.fill(0.0);
        }
        flora.stands.push(s);
    }
    flora.refresh_crowns(Some(&world));
    (world, flora)
}

/// A spread step's refresh that splices nothing (the step read none of these stands).
fn refresh_unspliced(flora: &mut Flora, world: &World) {
    let (splices, structural) = StandEdits::new(&Active::all(), &flora.stands).take();
    assert!(flora.crowns.refresh_spliced(&flora.config, &flora.stands, &splices, &structural, world.config().wrap(), false), "a spliced refresh");
}

fn index_of(flora: &Flora, site: Site) -> usize {
    flora.stands.iter().position(|s| s.site == site).expect("the stand")
}

#[test]
fn a_bite_of_mycelium_between_steps_is_what_a_rebuild_gives_its_readers() {
    let (world, mut flora) = fixture();
    assert_eq!(flora.crowns_rebuild_diff(&world), None, "fresh crowns");
    let wood = flora.stands[index_of(&flora, CAP)].wood;
    assert!(flora.take_mycelium(CAP, 0.25 * wood).is_some(), "the glowcap's mycelium is eaten");
    refresh_unspliced(&mut flora, &world);
    let i = index_of(&flora, CAP);
    let stand = flora.stands[i];
    assert!(stand.wood < wood, "the bite took wood");
    // The cache still holds the crown read before the bite: a whole comparison differs here.
    let kept = *flora.crowns.reach.crown(i, CAP.x).expect("a crown");
    assert!(!kept.matches(&stand), "the glowcap's crown is the one read before the bite");
    // No reader gets it, and the index lists every stand a rebuild's does.
    let view = flora.view();
    assert!(view.cached_crown(&view.stands[i]).is_none(), "a crown that no longer matches is not handed out");
    assert_eq!(flora.crowns_rebuild_diff(&world), None, "what readers read is a rebuild's");
}

#[test]
fn a_crown_that_outgrew_its_footprint_unspliced_is_a_difference() {
    let (world, mut flora) = fixture();
    let i = index_of(&flora, TREE);
    let sc = flora.config.species(Species::Bloomcrown).clone();
    flora.stands[i].wood = sc.alive_min * 1.01;
    flora.refresh_crowns(Some(&world));
    let small = crate::Crown::of(&flora.config, &flora.stands[i], flora.config.voxel_m).max_disc_span();
    flora.stands[i].wood = sc.wood_max;
    let large = crate::Crown::of(&flora.config, &flora.stands[i], flora.config.voxel_m).max_disc_span();
    assert!(large > small, "fixture: the grown tree reaches more columns ({small} -> {large})");
    refresh_unspliced(&mut flora, &world);
    let diff = flora.crowns_rebuild_diff(&world);
    assert!(diff.as_deref().is_some_and(|d| d.contains("misses stand")), "a reader of the index would miss the tree: {diff:?}");
}

//! EDITOR-VANISH-TESTS (independent): the encoder's side of "an edit to a world that is not
//! running shows at once" (the owner, 2026-11-30, "yes make them vanish").
//!
//! A world version posted with its changes made while the world did not run (the snapshot's
//! `still`, set by the host) must draw them as they stand: a stand it drops is gone from the
//! receiver's image (not left leaving on a frame clock a paused world holds still), one it
//! adds arrives settled (whole, not growing in). A stand that left in an earlier, running
//! version keeps its fade (the running look is not to change), and so does one born while
//! running. Checked through the snapshot path the pack thread uses (`fill_scene`, then
//! `encode_snapshot`) into [`FeedImage`], the receiver's CPU stand-in, for the sparse walk
//! and the full walk. Time is supplied: the paused version is encoded at the same clock as the
//! running one before it.
#![forbid(unsafe_code)]

use super::*;

fn id_on(flora: &Flora, x: u32) -> u64 {
    plant_on(flora, Site { x, y: 2, z: 3 }).1
}

/// **A paused removal is gone at once and a paused birth arrives whole, while a removal and a
/// birth of the running version before keep their fades.** Three umbrellafronds (x 3, 8,
/// 13). Running version at 1 s: the one on x 3 cleared and one seeded on x 18. Paused version
/// at the same 1 s: the one on x 8 cleared and one seeded on x 21. In the receiver's image
/// afterwards: x 8's is gone; x 21's is settled; x 3's is still there, leaving; x 18's is
/// still fading in (not settled). Rejects a still version that settles or removes every
/// fading stand, one that fades its own changes, and a running version taken as still.
#[test]
fn vanish_indep_a_paused_version_draws_its_own_changes_at_once_and_keeps_the_running_fades() {
    let world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let cfg = encoder_config(&world);
    let lib = models(&world);
    let wood = |flora: &Flora| flora.config().species(Species::Umbrellafrond).wood_max * 0.8;
    for sparse in [true, false] {
        let mut flora = three(&world);
        let mut e = Encoder::new(&cfg, lib.clone()).unwrap();
        e.set_pool(Some(pool()));
        e.set_sparse(sparse);
        let mut copier = SnapshotCopier::new(0);
        let mut feed = FieldFeed::new(pool());
        let mut snap = PackSnapshot::default();
        let mut img = FeedImage::default();
        copier.fill_scene(&world.view(), flora.view(), fauna.view(), &mut feed, &mut snap);
        img.apply(&e.whole_snapshot(&mut snap, 0.0));
        let (gone_running, gone_paused) = (id_on(&flora, 3), id_on(&flora, 8));

        // The running version.
        assert!(flora.apply(&world, Command::Clear { x: 3, z: 3 }));
        assert!(flora.apply(&world, Command::Seed { x: 18, z: 3, species: Species::Umbrellafrond, wood: wood(&flora) }));
        let born_running = id_on(&flora, 18);
        copier.fill_scene(&world.view(), flora.view(), fauna.view(), &mut feed, &mut snap);
        snap.still = false;
        img.apply(&e.encode_snapshot(&mut snap, 1.0));
        // The paused version, no time since.
        assert!(flora.apply(&world, Command::Clear { x: 8, z: 3 }));
        assert!(flora.apply(&world, Command::Seed { x: 21, z: 3, species: Species::Umbrellafrond, wood: wood(&flora) }));
        let born_paused = id_on(&flora, 21);
        copier.fill_scene(&world.view(), flora.view(), fauna.view(), &mut feed, &mut snap);
        snap.still = true;
        img.apply(&e.encode_snapshot(&mut snap, 1.0));

        let rec = |id: u64| img.instances.values().find(|r| r.stand_id() == id).copied();
        let settled = |r: &Instance| r.bits & crate::sink::gpu::voxel::encode::BIT_SETTLED != 0;
        assert!(rec(gone_paused).is_none(), "sparse {sparse}: the stand cleared while paused is still in the image: {:?}", rec(gone_paused).map(|r| r.bits));
        let r = rec(born_paused).unwrap_or_else(|| panic!("sparse {sparse}: the stand seeded while paused is not in the image"));
        assert!(settled(&r) && !r.leaving(), "sparse {sparse}: the stand seeded while paused is not drawn whole (bits {:#x})", r.bits);
        let r = rec(gone_running).unwrap_or_else(|| panic!("sparse {sparse}: the stand cleared while the world ran lost its fade: gone at once"));
        assert!(r.leaving(), "sparse {sparse}: the stand cleared while the world ran is not leaving (bits {:#x})", r.bits);
        let r = rec(born_running).unwrap_or_else(|| panic!("sparse {sparse}: the stand seeded while the world ran is not in the image"));
        assert!(!settled(&r), "sparse {sparse}: the stand seeded while the world ran lost its fade-in: drawn settled (bits {:#x})", r.bits);
    }
}

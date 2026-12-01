//! **APP-SHARES-TESTS (independent pass): the packets from the published cover are main's.**
//! On main the live copier lent the renderer the live cover itself; the full copier
//! (`fill_scene`) clones the whole live cover, which is the same content. Now the live copier
//! publishes a partial copy (`RenderCover`). Two copiers and two encoders, configured alike,
//! take the same layers each tick: one through the publication, one through the whole clone.
//! Their packets must be equal record for record, and their glow and terrain lanes equal, every
//! tick, while each packet is held across the next step (two snapshots in turn, as a packet in
//! flight), through flowers opened and drained, a vine cleared by the editor (its slots
//! swap-removed) and painted again, and the plant layer loaded unindexed (the face lookup
//! unbuilt until the plants step).

use super::*;

#[test]
fn packets_from_the_publication_equal_packets_from_the_whole_cover_through_edits_and_a_load() {
    let (mut world, mut flora) = busy(20);
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut live, mut full) = pair(&world, true);
    full.set_sparse(true);
    let (mut lc, mut fc) = (SnapshotCopier::new(0), SnapshotCopier::new(0));
    let (mut lf, mut ff) = (FieldFeed::new(pool()), FieldFeed::new(pool()));
    let mut ls = [PackSnapshot::default(), PackSnapshot::default()];
    let mut fs = [PackSnapshot::default(), PackSnapshot::default()];
    let nectar = flora.config().latticevine.nectar_per_flower();
    let root = flora.view().cover.vines()[0].root;
    let faces: Vec<Face> = flora.view().cover.iter().map(|c| c.face).collect();
    assert!(faces.len() >= 4, "fixture: the two vines' faces");
    for i in 0..24u32 {
        match i {
            1 => {
                for &f in &faces[..3] {
                    assert!(flora.set_spur(f, cubarium_voxel_flora::SpurPhase::Flower, nectar));
                }
            }
            2 => assert!(flora.take_nectar(faces[1], nectar / 2.0).is_some()),
            3 => assert!(flora.set_spur(faces[3], cubarium_voxel_flora::SpurPhase::Fruit, 1e-4)),
            6 => assert!(flora.clear_vines_at(root) > 0, "the editor clears the first vine"),
            8 => {
                flora.paint_vine(&world, root, 1.0).expect("the editor paints it again");
                let f = flora.view().cover.iter().last().unwrap().face;
                assert!(flora.set_spur(f, cubarium_voxel_flora::SpurPhase::Flower, nectar));
            }
            12 => {
                flora = cubarium_voxel_flora::snapshot::decode_unindexed(&cubarium_voxel_flora::snapshot::encode(&flora)).expect("the plants load");
                assert!(!flora.view().cover.indexed_for(flora.config()), "fixture: loaded unindexed");
            }
            _ => tick(&mut flora, &mut world),
        }
        let k = (i % 2) as usize;
        lc.fill_live_scene(&world.view(), &flora, &fauna, &mut lf, &mut ls[k]);
        fc.fill_scene(&world.view(), flora.view(), fauna.view(), &mut ff, &mut fs[k]);
        assert!(ls[k].shared_cover().is_some() && fs[k].shared_cover().is_none(), "fixture: one copier publishes, one clones");
        let now = f64::from(i) * cubarium_voxel::DT;
        let a = live.encode_snapshot(&mut ls[k], now);
        let b = full.encode_snapshot(&mut fs[k], now);
        same(&a, &b, &format!("tick {i}"));
        assert_eq!((&a.material, &a.fields, &a.freed), (&b.material, &b.fields, &b.freed), "tick {i}: terrain and fields");
        assert_eq!(a.glow.is_some(), b.glow.is_some(), "tick {i}: glow sent");
        if let (Some(ga), Some(gb)) = (&a.glow, &b.glow) {
            for clock in [now, now + 0.25, now + 3.0] {
                assert!(ga.at(clock) == gb.at(clock), "tick {i}: glow at {clock}");
            }
        }
    }
}

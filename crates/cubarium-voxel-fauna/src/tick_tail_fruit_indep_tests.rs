//! **TICK-TAIL, independent pass: the seedporter's fruit offers are main's** (mounted in
//! `glider`). The bead patch of a seen vine face is now summed only after the line test; the
//! oracle is main's (d24fd30e2) `fruit_offers_from`, copied below verbatim except for its name
//! and counters (`Stats`) that only record what the fixture exercised. Every offer (distance,
//! key, site, point, fare) is compared through `{:?}`, which prints each f64's shortest
//! round-trip form, so a fare that differs in any bit fails.
//!
//! The fixture is built for what World 5 would not show: a vine whose faces a rock pillar hides
//! (offers dropped by the line, with larvae merged into them), a vine in clear view with larvae
//! merged into its fruit offer, faces at equal distances (equal sort distances), a range at
//! exactly an offer's distance and just below it, and bodies that see nothing.

use super::*;
use crate::larva::{Cohort, LarvaHost};
use crate::{Command, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, SpurPhase, VineSeed};

#[derive(Default, Debug)]
pub(super) struct Stats {
    pub(super) seen: usize,
    pub(super) clear: usize,
    pub(super) blocked_vine: usize,
    pub(super) equal_distance: usize,
    merged_into_vine: Vec<u64>,
    pub(super) merged_clear: usize,
    pub(super) merged_blocked: usize,
}

const V: f64 = 0.25;
/// fixture: the vine wall's column; its −x faces look at the bodies.
const WALL: u32 = 20;

/// fixture: a 40 × 16 floor of soil (rows 1–2), a rock wall at x 20 (rows 3–9), and a rock
/// pillar at x 16–17, z 0–3 (rows 3–12) hiding the wall's low-z faces from the open floor.
fn world() -> World {
    let mut w = World::empty(VoxelConfig { width: 40, height: 16, depth: 16, voxel_m: V, seed: 5, day: DayClock { start_hour: 10.0, ..DayClock::default() }, soil_hold_deg: 0.0, ..VoxelConfig::default() });
    for z in 0..16 {
        for x in 0..40_i64 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 3..=9 {
            w.apply(WorldCommand::SetMaterial { x: i64::from(WALL), y, z, material: Material::Rock });
        }
        if z <= 3 {
            for x in 16..=17 {
                for y in 3..=12 {
                    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
    }
    w
}

/// fixture: vine A covers the wall's −x side over z 5–13, vine B over z 0–3 (behind the
/// pillar), rows 3–7, grown outward from their first faces; every face in fruit, with stocks
/// that vary so a patch's sum depends on which faces it holds.
fn flora(world: &World) -> (Flora, u64, u64) {
    let mut flora = Flora::new(FloraConfig::default());
    let grow = |flora: &mut Flora, z0: u32, zs: std::ops::RangeInclusive<u32>| {
        let first = Face::new(WALL, 3, z0, FaceDir::NegX);
        let id = flora
            .seed_vine(world, VineSeed { root: Site { x: WALL - 1, y: 2, z: z0 }, first, reserve: 100.0, lineage: None })
            .expect("fixture: a vine");
        let mut faces = vec![first];
        for dz in 0..16_i64 {
            for z in [i64::from(z0) - dz, i64::from(z0) + dz] {
                // The fixture's own rows, not a world edge: rows outside `zs` are skipped.
                let Some(z) = u32::try_from(z).ok().filter(|z| zs.contains(z)) else {
                    continue;
                };
                for y in 3..=7 {
                    let f = Face::new(WALL, y, z, FaceDir::NegX);
                    if f != first && flora.view().cover.face(f).is_none() && flora.cover_face(world, id, f, 0.6) {
                        faces.push(f);
                    }
                }
            }
        }
        for (k, &f) in faces.iter().enumerate() {
            assert!(flora.set_spur(f, SpurPhase::Fruit, 1e-3 * (1.0 + 0.37 * (k % 5) as f64)), "fixture: fruit");
        }
        assert!(faces.len() >= 3 * zs.clone().count(), "fixture: vine at z {zs:?} covered ({} faces)", faces.len());
        id
    };
    let a = grow(&mut flora, 9, 5..=13);
    let b = grow(&mut flora, 1, 0..=3);
    (flora, a, b)
}

/// Bellwing larvae, hatched and many, on `host`.
fn larvae(fauna: &mut Fauna, host: LarvaHost, site: Site) {
    let sc = fauna.config().founder(Founder::Bellwing).core;
    let (count, organic) = (400.0, 400.0 * 2e-4);
    let c = Cohort { count, organic, mineral: sc.n_tissue * organic, energy: sc.energy_density * organic, age_s: sc.reproduction.incubation_s + 100.0, unfed_s: 0.0, mother: None, dose: 0.0 };
    fauna.introduce_larvae(Founder::Bellwing, host, site, None, c);
}

#[test]
fn the_fruit_offers_are_mains_with_lines_blocked_larvae_merged_and_ties() {
    let world = world();
    let (flora, a, b) = flora(&world);
    let view = world.view();
    let fv = flora.view();
    let mut fauna = Fauna::new(crate::larva::insect_config());
    larvae(&mut fauna, LarvaHost::Vine(a), Site { x: WALL - 1, y: 2, z: 9 });
    larvae(&mut fauna, LarvaHost::Vine(b), Site { x: WALL - 1, y: 2, z: 1 });
    // fixture: hungry seedporters on the open floor and beside the wall, facing it (+x is
    // heading π/2), one facing away, one straight across from vine A's middle (z 9) so faces
    // at z 9 ± k sit at equal distances.
    let half_pi = std::f64::consts::FRAC_PI_2;
    let poses: [(u32, u32, f64); 10] =
        [(18, 9, half_pi), (17, 9, half_pi), (14, 9, half_pi), (18, 5, half_pi), (14, 2, half_pi), (13, 1, half_pi + 0.3), (18, 2, half_pi), (12, 6, half_pi - 0.5), (17, 12, half_pi + 0.4), (18, 9, -half_pi)];
    for (x, z, h) in poses {
        assert!(
            fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder: Founder::Seedporter, stores: StartingStores::HUNGRY, heading_rad: h }),
            "fixture: a seedporter at ({x}, {z})"
        );
    }
    let mut stats = Stats::default();
    let mut compared = 0;
    let mut nothing = 0;
    for i in 0..fauna.animals().len() {
        let ac = fauna.animals()[i];
        let phys = *fauna.config.founder(Founder::Seedporter);
        let sight = phys.senses.sight_range_m(true) * phys.senses.sight_still_fraction.max(0.0);
        let mut ranges = vec![sight, 2.0, 6.0, 0.0];
        // Exactly an offer's distance (the limit is inclusive), and the float just below.
        let mut probe = Stats::default();
        if let Some(all) = main_fruit_offers_from(&fauna.see(), i, &view, &fv, 50.0, true, None, &mut probe) {
            for o in all.iter().take(3) {
                ranges.push(o.0);
                ranges.push(o.0.next_down());
            }
        }
        for range in ranges {
            for patches in [true, false] {
                let want = main_fruit_offers_from(&fauna.see(), i, &view, &fv, range, patches, None, &mut stats);
                let got = fruit_offers_from(&fauna.see(), i, &view, &fv, range, patches, None);
                assert_eq!(format!("{got:?}"), format!("{want:?}"), "body {} at ({:.2}, {:.2}), range {range}, patches {patches}", ac.id, ac.pose.x, ac.pose.z);
                let via = fruit_offers(&fauna, i, &view, &fv, range, patches);
                assert_eq!(format!("{via:?}"), format!("{want:?}"), "body {} through the index, range {range}, patches {patches}", ac.id);
                compared += 1;
                nothing += usize::from(want.is_some_and(|w| w.is_empty()));
            }
        }
    }
    // What the fixture exercised (from main's own run, not the new code's).
    assert!(compared > 50, "compared {compared}");
    assert!(stats.blocked_vine > 0, "fixture: vine offers hidden by the pillar ({stats:?})");
    assert!(stats.clear > 0 && stats.seen > stats.clear, "fixture: offers kept and dropped ({stats:?})");
    assert!(stats.merged_clear > 0, "fixture: larvae merged into a clear vine fruit offer ({stats:?})");
    assert!(stats.merged_blocked > 0, "fixture: larvae merged into a hidden vine fruit offer ({stats:?})");
    assert!(stats.equal_distance > 0, "fixture: offers at equal distances ({stats:?})");
    assert!(nothing > 0, "fixture: a body that sees nothing");
}

/// Main's (d24fd30e2) `fruit_offers_from`, verbatim but for its name and the `stats` counters.
#[allow(clippy::too_many_arguments)]
pub(super) fn main_fruit_offers_from(fauna: &crate::live::See<'_>, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, range: f64, patches: bool, ix: Option<&crate::maps::forage::ForageIndex>, stats: &mut Stats) -> Option<Vec<Offer>> {
    use crate::crave::Fare;
    use crate::maps::forage::Kind;
    let a = fauna.animals[i];
    let founder = a.founder?;
    let phys = *fauna.config.founder(founder);
    let glider = phys.glider?;
    let table = phys.senses;
    let c = view.config;
    let v = c.voxel_m;
    let ring = c.wrap_m();
    let geometry = crate::body_of(&fauna.config, &a)?;
    let origin = crate::senses::cone_origin(view, &a.pose, a.sense_layer(v), &geometry);
    let cos_half = table.sight_half_angle_deg.to_radians().cos() - 1e-12;
    let (fx, fz) = a.pose.forward();
    let mut seen: Vec<Offer> = Vec::new();
    if range > 0.0 {
        // REFLEX-FIX: only the stands in the columns within `range` (every stand farther
        // across is beyond it); the offers are sorted by distance and unique key below, so
        // the order they are gathered in changes nothing.
        let stands: Box<dyn Iterator<Item = &cubarium_voxel_flora::Stand> + '_> = match ix {
            Some(ix) => Box::new(ix.near((a.pose.x, a.pose.z), range, Kind::Fruit).into_iter().filter_map(|k| fv.stands.get(k as usize))),
            None => Box::new(stands_in_columns(fv, view, a.pose.x, range)),
        };
        for stand in stands.filter(|s| s.fruit > 0.0 && climbable(fv, s, &glider)) {
            let sx = (f64::from(stand.site.x) + 0.5) * v;
            let sz = (f64::from(stand.site.z) + 0.5) * v;
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
            let dh = (dx * dx + dz * dz).sqrt();
            let my = crate::surface_m(stand.site.y, v) + 0.5 * fv.config.species(stand.species).crown_height_m_at(stand.wood);
            let d3 = (dh * dh + (my - origin.1).powi(2)).sqrt();
            if d3 > range || (dh > 0.0 && (dx * fx + dz * fz) / dh < cos_half) {
                continue;
            }
            // NUTS: fruit hidden among a crown's leaves is seen only from close by.
            if !fruit_in_sight(fv, stand, d3) {
                continue;
            }
            let mut fare = Fare::default();
            fare.stand_fruit(fv, &phys, stand, stand.fruit);
            seen.push((d3, stand.id, stand.site, (sx, my, sz), fare));
        }
    }
    // REACH-HEIGHTS: fruit on a vine is food too. Sight is at the bead face, while
    // the walking destination is the accessible foot of the wall it must climb.
    if range > 0.0 {
        // REFLEX-FIX: the covered wall faces in the columns within `range` and one more
        // (a face's front voxel is at most a column off it), read at their slots (a face
        // lookup per wall face cost more than main's scan of every face).
        let col_m = |x: u32| ring.delta((a.pose.x, a.pose.z), ((f64::from(x) + 0.5) * v, a.pose.z)).0.abs();
        // FAUNA-MAPS: the index's faces by their own column, within `range` and a column.
        let walls: Box<dyn Iterator<Item = &cubarium_voxel_flora::CoveredFace> + '_> = match ix {
            Some(ix) => Box::new(ix.near((a.pose.x, a.pose.z), range + v, Kind::FruitFace).into_iter().filter_map(|k| fv.cover.in_slot(k as usize))),
            None => {
                let lim = range + v;
                Box::new(fv.cover.wall_covered_in_columns(move |x| col_m(x) <= lim))
            }
        };
        for fruit in walls.filter(|f| f.fruit > 0.0 && !f.face.dir.is_underside()) {
            let face = fruit.face;
            let Some((x, y, z)) = face.front(view) else { continue };
            let (sx, sz, my) = ((f64::from(x) + 0.5) * v, (f64::from(z) + 0.5) * v, (f64::from(y) + 0.5) * v);
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
            let dh = dx.hypot(dz);
            let d3 = dh.hypot(my - origin.1);
            if d3 > range || (dh > 0.0 && (dx * fx + dz * fz) / dh < cos_half) { continue; }
            let Some(foot) = flight::support_below(view, sx, sz, my) else { continue };
            let (low, high) = body_rows(crate::surface_m(foot.y, v), shape(&phys, a.body), v);
            if !(low..=high).any(|row| row >= 0 && fv.cover.face(VineFace::new(face.x, row as u32, face.z, face.dir)).is_some()) { continue; }
            let mut fare = Fare::default();
            let stock = if patches {
                let reach = shape(&phys, a.body).r + phys.body_at(a.body).mouth_reach_m;
                flight::vine_patch(view, fv, (sx, my, sz), reach, cubarium_voxel_flora::SpurPhase::Fruit).iter().map(|r| r.stock).sum::<f64>().max(fruit.fruit)
            } else {
                fruit.fruit
            };
            fare.vine_fruit(fv, &phys, stock);
            seen.push((d3, vine_fruit_key(view, face), foot, (sx, my, sz), fare));
        }
    }
    // LARVA §4: a host's larvae are seen by close search, within its larva sight.
    let near = range.min(phys.larva_sight_m);
    if near > 0.0 && phys.eating_diet().eats(Food::Larva) {
        // SP-MEAL: a vine's larvae are seen on the nearest leafy face of the vine within that
        // sight and its field that it can reach from the ground below (a covered face of that
        // column in its body rows at the foot, as for vine fruit), where its mouth reaches
        // them ([`glider_larva_in_reach`]). It was the vine's anchor face alone, so a body
        // beside a vine's low faces did not see larvae its mouth would reach there.
        let vine_faces = larva_vine_faces(fauna, view, fv, &a, &phys, origin, near, (fx, fz), cos_half, ix);
        for (host, h) in fauna.larvae.hosts() {
            let Some((_, tissue)) = crate::larva::visible(fauna, *host) else {
                continue;
            };
            match *host {
                // RS-RIMLING: no field hosts in these worlds.
                crate::larva::LarvaHost::Field { .. } => continue,
                crate::larva::LarvaHost::Stand(id) => {
                    let Some(stand) = fv.stand_in(h.site, cubarium_voxel_flora::FaceLayer::Plant).filter(|s| s.id == id) else { continue };
                    if !climbable(fv, stand, &glider) {
                        continue;
                    }
                    let Some((low, high)) = crate::larva::crown_band(fv, stand) else { continue };
                    let sx = (f64::from(stand.site.x) + 0.5) * v;
                    let sz = (f64::from(stand.site.z) + 0.5) * v;
                    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
                    let dh = dx.hypot(dz);
                    let my = 0.5 * (low + high);
                    let d3 = dh.hypot(my - origin.1);
                    if d3 > near || (dh > 0.0 && (dx * fx + dz * fz) / dh < cos_half) {
                        continue;
                    }
                    // Seen with its fruit: the larvae join that source's offer.
                    if let Some(s) = seen.iter_mut().find(|s| s.1 == id) {
                        s.4.larvae(fauna, &phys, h.lineage, tissue);
                        continue;
                    }
                    let mut fare = Fare::default();
                    fare.larvae(fauna, &phys, h.lineage, tissue);
                    seen.push((d3, id, stand.site, (sx, my, sz), fare));
                }
                crate::larva::LarvaHost::Vine(owner) => {
                    let Some(&(d3, face, foot, (sx, my, sz))) = vine_faces.get(&owner) else { continue };
                    let key = vine_fruit_key(view, face);
                    if let Some(s) = seen.iter_mut().find(|s| s.1 == key) {
                        stats.merged_into_vine.push(key);
                        s.4.larvae(fauna, &phys, h.lineage, tissue);
                        continue;
                    }
                    let mut fare = Fare::default();
                    fare.larvae(fauna, &phys, h.lineage, tissue);
                    seen.push((d3, key, foot, (sx, my, sz), fare));
                }
            }
        }
    }
    seen.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    // EDGE: of those it sees, the nearest it can walk to on its route graph.
    stats.seen += seen.len();
    let vine_seen = seen.iter().filter(|s| s.1 >> 62 == 3).count();
    stats.equal_distance += seen.windows(2).filter(|w| w[0].0 == w[1].0).count();
    let clear: Vec<Offer> = seen.into_iter().filter(|s| crate::perception::line_clear(view, a.id, origin, s.3)).collect();
    stats.clear += clear.len();
    for k in std::mem::take(&mut stats.merged_into_vine) {
        if clear.iter().any(|o| o.1 == k) { stats.merged_clear += 1 } else { stats.merged_blocked += 1 }
    }
    stats.blocked_vine += vine_seen - clear.iter().filter(|s| s.1 >> 62 == 3).count();
    Some(clear)
}

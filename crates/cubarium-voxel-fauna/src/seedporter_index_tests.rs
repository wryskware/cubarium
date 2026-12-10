//! **REFLEX-FIX: the seedporter's scans by column** ([`fruit_offers`], [`stands_within`]).
//! The column-bounded scans must give exactly what the linear passes they replace gave —
//! kept verbatim below from `main` 9e7b43ab as the oracles — for every seedporter of a wide
//! plain (stands and a vine wall in fruit across the ring's seam), at its own pose through
//! real ticks (fruit eaten, plant steps) and at random poses and headings, for several
//! sight ranges, with and without patches. Several seeds. No tuned number is asserted.

use super::*;
use crate::{Command, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Species, SpurPhase, VineSeed, Command as FloraCommand};

fn fruit_offers_linear(fauna: &Fauna, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, range: f64, patches: bool) -> Option<Vec<Offer>> {
    use crate::crave::Fare;
    let a = fauna.animals()[i];
    let founder = a.founder?;
    let phys = *fauna.config.founder(founder);
    let glider = phys.glider?;
    let table = phys.senses;
    let c = view.config;
    let v = c.voxel_m;
    let ring = f64::from(c.width) * v;
    let geometry = crate::body_of(&fauna.config, &a)?;
    let origin = crate::senses::cone_origin(view, &a.pose, a.sense_layer(v), &geometry);
    let cos_half = table.sight_half_angle_deg.to_radians().cos() - 1e-12;
    let (fx, fz) = a.pose.forward();
    let mut seen: Vec<Offer> = Vec::new();
    if range > 0.0 {
        for stand in fv.stands.iter().filter(|s| s.fruit > 0.0 && climbable(fv, s, &glider)) {
            let sx = (f64::from(stand.site.x) + 0.5) * v;
            let sz = (f64::from(stand.site.z) + 0.5) * v;
            let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, sx, sz, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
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
        for fruit in fv.cover.iter().filter(|f| f.fruit > 0.0 && !f.face.dir.is_underside()) {
            let face = fruit.face;
            let Some((x, y, z)) = face.front(view) else { continue };
            let (sx, sz, my) = ((f64::from(x) + 0.5) * v, (f64::from(z) + 0.5) * v, (f64::from(y) + 0.5) * v);
            let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, sx, sz, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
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
        let vine_faces = larva_vine_faces(fauna, view, fv, &a, &phys, origin, near, (fx, fz), cos_half, None);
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
                    let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, sx, sz, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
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
    let clear: Vec<Offer> = seen.into_iter().filter(|s| crate::perception::line_clear(view, a.id, origin, s.3)).collect();
    Some(clear)
}

fn stands_within_linear(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    a: &Animal,
    search_m: f64,
    keep: impl Fn(&cubarium_voxel_flora::Stand) -> bool,
) -> Vec<(f64, u64, Site)> {
    let v = view.config.voxel_m;
    let mut out: Vec<(f64, u64, Site)> = fv
        .stands
        .iter()
        .filter(|s| keep(s))
        .filter_map(|s| {
            let sx = (f64::from(s.site.x) + 0.5) * v;
            let sz = (f64::from(s.site.z) + 0.5) * v;
            let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, sx, sz, view.config.wrap_m());
            let d = (dx * dx + dz * dz).sqrt();
            (d <= search_m).then_some((d, s.id, s.site))
        })
        .collect();
    out.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    out
}

const V: f64 = 0.25;
const W: u32 = 256;
const H: u32 = 24;
const D: u32 = 12;
const SURFACE_Y: u32 = 3;
const WALLS: [u32; 3] = [40, 128, 252];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / f64::from(1u32 << 31)
    }
}

/// A wide plain (64 m round, wider than any sight) with three rock walls, one by the seam,
/// each under a latticevine with faces in fruit and in flower; lanternberries hanging fruit
/// and other stands scattered, many by the seam; seedporters among them.
fn scene(seed: u64) -> (World, Flora, Fauna) {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed,
        day: DayClock { start_hour: 10.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for wx in WALLS {
            for y in SURFACE_Y + 1..=SURFACE_Y + 4 + (wx % 5) {
                world.apply(WorldCommand::SetMaterial { x: i64::from(wx), y, z, material: Material::Rock });
            }
        }
    }
    let mut c = FloraConfig::default();
    c.lanternberry.fruit_per_s = 1e-3;
    // FRUIT-RAIN off: this fixture's root water is not its question.
    c.lanternberry.fruit_dry_water = 0.0;
    c.lanternberry.fruit_wet_water = 0.0;
    c.lanternberry.fruit_cap = 2e-3;
    c.lanternberry.fruit_drop_s = 1e9;
    c.lanternberry.flower_s = 0.0;
    c.lanternberry.fruit_rest_s = 0.0;
    c.lanternberry.propagule_rate = 0.0;
    let mut flora = Flora::new(c);
    let mut taken = std::collections::BTreeSet::new();
    for k in 0..60 {
        // Half by the seam, half anywhere.
        let x = if k % 2 == 0 { (W - 12 + rng.below(24) as u32) % W } else { rng.below(u64::from(W)) as u32 };
        let z = rng.below(u64::from(D)) as u32;
        if WALLS.iter().any(|&wx| x.abs_diff(wx) <= 1) || !taken.insert((x, z)) {
            continue;
        }
        let species = if k % 3 == 0 { Species::Bloomcrown } else { Species::Lanternberry };
        let wood = flora.config().species(species).wood_max * (0.3 + 0.7 * rng.unit());
        let _ = flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood });
    }
    for wx in WALLS {
        let first = Face::new(wx, SURFACE_Y + 1, 0, FaceDir::NegX);
        let id = flora
            .seed_vine(&world, VineSeed { root: Site { x: wx - 1, y: SURFACE_Y, z: 0 }, first, reserve: 100.0, lineage: None })
            .expect("fixture: a vine founder");
        let mut faces = vec![first];
        for z in 0..D {
            for y in SURFACE_Y + 1..=SURFACE_Y + 4 + (wx % 5) {
                let f = Face::new(wx, y, z, FaceDir::NegX);
                if f != first && flora.cover_face(&world, id, f, 0.5 + 0.5 * rng.unit()) {
                    faces.push(f);
                }
            }
        }
        for &f in &faces {
            match rng.below(3) {
                0 => assert!(flora.set_spur(f, SpurPhase::Fruit, 1e-3 * (0.1 + rng.unit()))),
                1 => assert!(flora.set_spur(f, SpurPhase::Flower, 1e-4)),
                _ => {}
            }
        }
    }
    for _ in 0..40 {
        world.step();
        flora.step(&mut world);
    }
    assert!(flora.view().stands.iter().filter(|s| s.fruit > 0.0).count() >= 5, "fixture: stands in fruit");
    let mut fauna = Fauna::new(FaunaConfig::default());
    let teachers = fauna.config.teachers;
    for k in 0..6u32 {
        let x = if k % 2 == 0 { (W - 4 + 3 * k) % W } else { 20 + 37 * k };
        let z = (3 * k) % D;
        if fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder: Founder::Seedporter, stores: StartingStores::HUNGRY, heading_rad: k as f64 }) {
            let id = fauna.animals().last().unwrap().id;
            fauna.set_controller(id, crate::heuristic(Founder::Seedporter, teachers));
        }
    }
    assert!(fauna.animals().len() >= 4, "fixture: seedporters");
    (world, flora, fauna)
}

/// Every seedporter of `fauna`: the column scans equal the linear ones.
fn assert_same(fauna: &Fauna, view: &VoxelView<'_>, fv: &FloraView<'_>, what: &str) -> usize {
    let mut seen = 0;
    for i in 0..fauna.animals().len() {
        let a = fauna.animals()[i];
        let Some(phys) = a.founder.map(|f| *fauna.config.founder(f)) else { continue };
        let Some(glider) = phys.glider else { continue };
        let sight = phys.senses.sight_range_m(true) * phys.senses.sight_still_fraction.max(0.0);
        for range in [sight, 0.5 * sight, 3.0, 20.0, 0.0] {
            for patches in [false, true] {
                let new = fruit_offers(fauna, i, view, fv, range, patches);
                let old = fruit_offers_linear(fauna, i, view, fv, range, patches);
                assert_eq!(new, old, "{what}: body {} range {range} patches {patches}", a.id);
                seen += new.map_or(0, |v| v.len());
            }
        }
        for search in [glider.check_search_m, 2.0, 9.0, 40.0] {
            let keep = |s: &cubarium_voxel_flora::Stand| climbable(fv, s, &glider);
            assert_eq!(
                stands_within(fauna.see().core(), view, fv, &a, &glider, search, crate::maps::forage::Oracle::Check, keep),
                stands_within_linear(view, fv, &a, search, keep),
                "{what}: body {} stands within {search}", a.id
            );
        }
    }
    seen
}

/// **The column scans equal the linear passes**, at the seedporters' own poses through real
/// ticks (fruit eaten, plant steps) and at random poses and headings across the seam.
#[test]
fn column_scans_equal_the_linear_passes() {
    for seed in [11, 23, 909] {
        let (mut world, mut flora, mut fauna) = scene(seed);
        let mut rng = Rng(seed);
        let mut offers = 0;
        for tick in 0..60 {
            world.step();
            flora.step(&mut world);
            {
                let (view, fv) = (world.view(), flora.view());
                offers += assert_same(&fauna, &view, &fv, &format!("seed {seed} tick {tick}"));
                if tick % 10 == 0 {
                    let mut moved = fauna.clone();
                    moved.each_body_mut(|a| {
                        a.pose.x = rng.unit() * f64::from(W) * V;
                        a.pose.z = (0.5 + rng.unit() * f64::from(D - 1)) * V;
                        a.pose.heading_rad = rng.unit() * std::f64::consts::TAU;
                        a.site.x = (a.pose.x / V) as u32 % W;
                    });
                    offers += assert_same(&moved, &view, &fv, &format!("seed {seed} tick {tick} moved"));
                }
            }
            fauna.step_with(&world, &mut flora, 1);
        }
        assert!(offers > 0, "seed {seed}: some offers seen");
    }
}

/// **FAUNA-MAPS M1: the forage index's answers equal the scans** it replaced, for every
/// seedporter of the wide plain at its own pose through real ticks and at random poses and
/// headings across the seam: the fruit by sight and the climbable stands (against the linear
/// passes above), the vine hosts of the tree check (against the x strip), and the roost ledges
/// in reach (against every ledge of the list), with the index warmed for the tick and checked
/// to answer.
#[test]
fn the_forage_index_answers_as_the_scans() {
    for seed in [11, 909] {
        let (mut world, mut flora, mut fauna) = scene(seed);
        let mut rng = Rng(seed);
        let all_due = [true; Founder::COUNT];
        let mut ledges_seen = 0;
        for tick in 0..30 {
            world.step();
            flora.step(&mut world);
            {
                let (view, fv) = (world.view(), flora.view());
                let _ = crate::step::ledges_of(fauna.core_mut(), &view, &fv);
                crate::maps::warm(fauna.core_mut(), &view, &fv, &all_due);
                let climb = fauna.config.founder(Founder::Seedporter).glider.expect("a glider").climb_min_stand_m;
                assert!(fauna.see().core().maps.forage.plants(&view, &fv, climb), "seed {seed} tick {tick}: the warmed index answers");
                let check = |fauna: &Fauna, what: &str| {
                    assert_same(fauna, &view, &fv, what);
                    let see = fauna.see();
                    let ix = &see.core().maps.forage;
                    let mut seen = 0;
                    for i in 0..fauna.animals().len() {
                        let a = fauna.animals()[i];
                        let phys = *fauna.config.founder(Founder::Seedporter);
                        for search in [2.0, 9.0, 40.0] {
                            let order = |p: &(f64, crate::larva::LarvaHost, (u64, Site, Option<VineFace>)), q: &(f64, crate::larva::LarvaHost, (u64, Site, Option<VineFace>))| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1));
                            let mut new = vine_hosts_from(&see, &view, &fv, &a, &phys, search, Some(ix));
                            let mut old = vine_hosts_from(&see, &view, &fv, &a, &phys, search, None);
                            new.sort_by(order);
                            old.sort_by(order);
                            assert_eq!(new, old, "{what}: body {} vine hosts within {search}", a.id);
                            // The ledges with a foot (a top) in reach, in the list's order.
                            let list = &see.core().ledges.1;
                            for (kind, end) in [(crate::maps::forage::Kind::LedgeFoot, true), (crate::maps::forage::Kind::LedgeTop, false)] {
                                let got = crate::step::ledges_pick(see.core(), &view, (a.pose.x, a.pose.z), search, kind).expect("the index was built from this read");
                                let ring = view.config.wrap_m();
                                let want: Vec<crate::Ledge> = list.iter().copied().filter(|l| {
                                    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), crate::pack::centre(if end { l.foot } else { l.top }, V));
                                    dx.hypot(dz) <= search
                                }).collect();
                                let order_ok = got.windows(2).all(|w| list.iter().position(|l| *l == w[0]) < list.iter().position(|l| *l == w[1]));
                                assert!(order_ok, "{what}: ledges in the list's order");
                                assert!(want.iter().all(|l| got.contains(l)), "{what}: body {} a ledge in reach {search} missing", a.id);
                                seen += want.len();
                            }
                        }
                    }
                    seen
                };
                ledges_seen += check(&fauna, &format!("seed {seed} tick {tick}"));
                if tick % 10 == 0 {
                    let mut moved = fauna.clone();
                    moved.each_body_mut(|a| {
                        a.pose.x = rng.unit() * f64::from(W) * V;
                        a.pose.z = (0.5 + rng.unit() * f64::from(D - 1)) * V;
                        a.pose.heading_rad = rng.unit() * std::f64::consts::TAU;
                        a.site.x = (a.pose.x / V) as u32 % W;
                    });
                    ledges_seen += check(&moved, &format!("seed {seed} tick {tick} moved"));
                }
            }
            fauna.step_with(&world, &mut flora, 1);
        }
        assert!(ledges_seen > 0, "seed {seed}: fixture: some ledges in reach");
    }
}

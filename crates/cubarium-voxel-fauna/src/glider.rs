//! **Gliders** (F3, the seedporter; `design/predation-and-flight-2026-09-28.md` §3.5, §3.7,
//! §3.9; Brief F3 in `design/handoffs/voxel-roster-2026-10-01.md`): a walker that climbs
//! the stems of tall stands and latticevine-covered faces, perches in crowns, glides down
//! from height, eats fruit and carries the seeds in its gut. A child of `step` (it shares
//! the tick's private helpers); `flight` answers its questions of the air.
//!
//! The modes ([`MobilityMode`]) and what drives each:
//!
//! - **`Ground`**: the walker's own act ([`founder_act`], fruit aside). Walking into the
//!   stem of a stand at least `climb_min_stand_m` tall (its centre within its radius and
//!   half a voxel of the stem, the stem ahead) starts a **stem climb**; blocked against a
//!   wall with a covered face in its body's rows ahead, a **vine climb**; blocked at an
//!   edge with at least `glide_min_height_m` of drop beyond it, a **glide** (the body is
//!   put just past the edge, clear of it).
//! - **`Climb`**: on a stand's stem ([`PerchAnchor::Stand`]) or a covered face
//!   ([`PerchAnchor::Vine`]), held in [`Mobility::perch`]. Up at `climb_speed_fraction` ×
//!   the walking pace at the held forward effort, costing `wall_climb_cost_factor` × the
//!   walking cost (the shredder's wall rule); [`Mobility::falling`] marks a climb **down**
//!   (full effort, the same cost). A stem climb ends perched on the crown's top layer
//!   (`CrownTop`), or in a downpour under its lowest layer (`Underside`, sheltered); a
//!   vine climb ends perched on the face where the cover stops (`VineFace`); a climb
//!   down ends on the ground.
//! - **`Perched`**: basal upkeep only; it may turn (on a crown) and eat. Forward effort
//!   glides off when the floor below is at least `glide_min_height_m` down (off a vine
//!   face, away from the wall), else climbs: down from a crown top or a vine, on up from
//!   under a crown. A downpour sends a crown-top perch down under its crown. A lost perch
//!   (the crown eaten or grown, the face uncovered) is a forced glide.
//! - **`Glide`**: no thrust; `glide_speed_fraction` × its ground cruise a second across,
//!   steered by `turn`, falling `1 / glide_ratio` of that; `glide_cost_factor` × basal in
//!   all (the upkeep included, F1's hover convention). It lands on the first crown top of
//!   a stand it could climb that it crosses at its centre column (perched), the floor of
//!   its centre column (walking), or a covered face it is pressed against (climbing).
//!
//! **Fruit** (§3.7): on the due tick with `feed`, the sated bite from the stand it holds
//! (its stem or crown) or else the nearest fruit in the mouth's reach — a fruiting crown
//! cell ([`Flora::take_stand_fruit`]) or a latticevine face in fruit
//! ([`Flora::take_fruit`]) — swallowed raw for later digestion. `seeds_per_fruit_organic`
//! of a seed-bearing bite (all three currencies, pro rata) goes into a **gut seed lot**
//! instead of the stomach; the lot is
//! voided at the body's support face no sooner than `gut_transit_s` after its last meal:
//! a stand's seeds into that face's seed bank ([`Flora::deposit_seeds`]), a latticevine's
//! into its vine seed bank ([`Flora::deposit_vine_seeds`]), which founds a vine at the
//! site's bank check where one can root.
//!
//! **A glider sleeps only perched** (step's `circadian`), and the roost reflex
//! ([`roost_reflex`]) takes a heuristic-driven one to a crown at its rest hour and in a
//! downpour.

use super::*;

use crate::flight::{self, EPS, PRESSED_M, Shape};
use crate::{Bloom, Glider, GutSeedLot, MobilityMode, Perch, PerchAnchor, PerchKind, SeedPlant, SeedVoid};
use cubarium_voxel_flora::{Face as VineFace, FaceDir, FloraView, StandLayer};

/// A glider's collision body: its footprint disc (half its width) and its height.
pub(crate) fn shape(phys: &crate::FounderPhysiology, body: f64) -> Shape {
    let g = phys.body_at(body);
    Shape {
        r: g.footprint_radius(),
        h: g.height_m.max(1e-6),
    }
}

/// Whether a stand's stem is one a glider climbs: foliage on it and a crown at least
/// `climb_min_stand_m` tall.
fn climbable(fv: &FloraView<'_>, stand: &cubarium_voxel_flora::Stand, glider: &Glider) -> bool {
    stand.foliage > 0.0
        && fv.config.species(stand.species).crown_height_m_at(stand.wood) >= glider.climb_min_stand_m - EPS
}

/// Minimum safe refuge rise over a ground Veilhound, metres. Derived from the
/// mature hunter so roosts remain safe when its reach or body geometry is retuned.
pub(crate) fn refuge_height_m(config: &crate::FaunaConfig) -> f64 {
    let hunter = config.founder(crate::Founder::Chorister);
    hunter.hunter.map_or(0.0, |h| h.strike_height_m(&hunter.body_at(hunter.core.body_max)))
}

/// A vaulttree crown above the ground hunter's reach; low saplings are no refuge.
pub(crate) fn safe_crown(fv: &FloraView<'_>, site: Site, v: f64, reach_m: f64) -> bool {
    fv.stands_on(site).iter().any(|s| s.species == cubarium_voxel_flora::Species::Vaulttree)
        && crown_span(fv, site).is_some_and(|(_, high)| {
            (high.cell + 1) as f64 * v - crate::surface_m(site.y, v) > reach_m
        })
}

/// A stand's foliage layers holding foliage, lowest and highest.
/// The face's plant, or its fungus where it holds no plant (`FaceLayer`).
fn crown_span(fv: &FloraView<'_>, site: Site) -> Option<(StandLayer, StandLayer)> {
    let stand = fv.stands_on(site).first()?;
    let layers: Vec<StandLayer> = fv
        .profile_layers(stand)
        .into_iter()
        .filter(|l| l.kind.bears_foliage() && l.stock > 0.0)
        .collect();
    let low = *layers.iter().min_by_key(|l| l.cell)?;
    let high = *layers.iter().max_by_key(|l| l.cell)?;
    Some((low, high))
}

/// The top of the support face under `(x, z)` at or below `y_m`, and that face.
fn floor_at(view: &VoxelView<'_>, x: f64, z: f64, y_m: f64) -> Option<(f64, Site)> {
    let site = flight::support_below(view, x, z, y_m + EPS)?;
    Some((crate::surface_m(site.y, view.config.voxel_m), site))
}

/// **The fruit a glider's mouth reaches** (F3). A stand's fruit hangs in its crown: it is
/// reached only from the stand the body holds — all of it perched on the crown, and while
/// climbing the stem a fruiting crown cell within its radius plus its mouth reach of its
/// middle. A vine face in fruit is reached from anywhere within that reach (the beads hang
/// on the wall down to its foot). `(the source, its stock)`.
///
/// **COLONIST-BODY: a walker's hands.** A body with no glider table whose diet holds fruit (the
/// colonist) reaches any stand's fruiting crown cell, as a vine face, within the same reach
/// of its middle: it picks from the ground what a glider climbs to.
pub(crate) fn glider_fruit_in_reach(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    a: &Animal,
    phys: &crate::FounderPhysiology,
) -> Option<(Bloom, f64)> {
    glider_fruit_source(view, fv, a, phys).map(|(b, n, _)| (b, n))
}

/// [`glider_fruit_in_reach`] with the place on its face of the stand it found
/// ([`flight::fruit_source_in_reach`], STILL-REST-4): the bite takes from that stand.
fn glider_fruit_source(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    a: &Animal,
    phys: &crate::FounderPhysiology,
) -> Option<(Bloom, f64, cubarium_voxel_flora::FaceLayer)> {
    if hand_picker(phys) {
        let (p, reach) = fruit_mouth(a, phys);
        return flight::fruit_source_in_reach(view, fv, p, reach, Some(None));
    }
    let held = match (a.mobility.mode, a.mobility.perch) {
        (
            MobilityMode::Perched | MobilityMode::Climb,
            Some(Perch {
                anchor: PerchAnchor::Stand { site, .. },
                ..
            }),
        ) => Some(site),
        _ => None,
    };
    if a.mobility.mode == MobilityMode::Perched
        && let Some(site) = held
        && let Some(stand) = fv.stand_at(site)
        && stand.fruit > 0.0
    {
        return Some((Bloom::Stand(site), stand.fruit, stand.place));
    }
    let (p, reach) = fruit_mouth(a, phys);
    flight::fruit_source_in_reach(view, fv, p, reach, held.map(Some))
}

/// **COLONIST-BODY: a walker that picks fruit by hand**: no glider table, fruit in its eating
/// diet. Its bite is [`hand_fruit_feed`] from the walker's own act.
pub(crate) fn hand_picker(phys: &crate::FounderPhysiology) -> bool {
    phys.glider.is_none() && phys.flight.is_none() && phys.eating_diet().eats(Food::Fruit)
}

/// **COLONIST-BODY: a hand picker's fruit bite** (the walker's act, [`super::founder_feed`]):
/// the fruit in its hands' reach ([`glider_fruit_in_reach`]), bitten as a glider bites it
/// ([`glider_fruit_bite`]: the gut's bite at fruit's yield, booked eaten, any seeds by the
/// lineage's gut seed table). Only while the eating latch is on; `false` with no fruit in
/// reach or no room for a bite.
pub(super) fn hand_fruit_feed(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    effort: f64,
) -> bool {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::HandFeed);
    if !fauna.animals[i].eating || !hand_picker(phys) {
        return false;
    }
    let Some((source, stock, place)) = glider_fruit_source(view, &flora.view(), &fauna.animals[i], phys) else {
        return false;
    };
    glider_fruit_bite(fauna, i, view, flora, manifest, phys, effort, (source, place), stock)
}

/// The mouth's point and reach for fruit: the body's middle, and its radius plus its mouth
/// reach (VINE-C: every fruiting vine face within it is one patch).
fn fruit_mouth(a: &Animal, phys: &crate::FounderPhysiology) -> ((f64, f64, f64), f64) {
    let s = shape(phys, a.body);
    (flight::mouth_point(a, s), s.r + phys.body_at(a.body).mouth_reach_m)
}

/// The nearest climbable stand the body walks in under: a stand rooted within a voxel of
/// its standing layer whose stem is within the body's radius and half a voxel of its
/// centre, or under the stand's lowest foliage layer (its radius), and not behind it. It
/// climbs into the crown from there.
fn stem_touched(view: &VoxelView<'_>, fv: &FloraView<'_>, a: &Animal, shape: Shape, glider: &Glider) -> Option<Site> {
    let c = view.config;
    let v = c.voxel_m;
    let ring = c.wrap_m();
    let (fx, fz) = a.pose.forward();
    let (cx, cz) = a.pose.column_in(v, c.wrap())?;
    let mut best: Option<(f64, Site)> = None;
    let mut consider = |stand: &cubarium_voxel_flora::Stand| {
        if stand.site.y.abs_diff(a.site.y) > 1 || !climbable(fv, stand, glider) {
            return;
        }
        let Some((low, _)) = crown_span(fv, stand.site) else {
            return;
        };
        let reach = (shape.r + 0.5 * v).max(low.radius_m);
        let sx = (f64::from(stand.site.x) + 0.5) * v;
        let sz = (f64::from(stand.site.z) + 0.5) * v;
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
        let d = (dx * dx + dz * dz).sqrt();
        if d > reach || dx * fx + dz * fz < -EPS {
            return;
        }
        if best.is_none_or(|(b, s)| d < b || (d == b && stand.site < s)) {
            best = Some((d, stand.site));
        }
    };
    match fv.stands_near(cx.rem_euclid(i64::from(c.width)), cz, c.width, c.depth) {
        Some(near) => {
            for k in near {
                consider(&fv.stands[k as usize]);
            }
        }
        None => {
            for s in fv.stands {
                consider(s);
            }
        }
    }
    best.map(|(_, s)| s)
}

/// The covered face of the wall the body is pressed against along its heading's axis, in
/// the rows its body spans: the lowest one.
fn vine_ahead(view: &VoxelView<'_>, fv: &FloraView<'_>, a: &Animal, shape: Shape) -> Option<VineFace> {
    if fv.cover.face_count() == 0 {
        return None;
    }
    let c = view.config;
    let v = c.voxel_m;
    let (cx, cz) = a.pose.column_in(v, c.wrap())?;
    let (dir, _) = axis_of(a.pose.heading_rad);
    let face_dir = match dir {
        (1, 0) => FaceDir::NegX,
        (-1, 0) => FaceDir::PosX,
        (0, 1) => FaceDir::NegZ,
        _ => FaceDir::PosZ,
    };
    let (lo, hi) = body_rows(a.pose.y_m, shape, v);
    // A footprint can span several fine voxels. Probe every plane it can touch,
    // rather than only the neighbour of its centre column.
    let columns = ((shape.r + PRESSED_M) / v).ceil() as i64 + 1;
    for step in 1..=columns {
        let (wx, wz) = (cx + step * dir.0, i64::from(cz) + step * dir.1);
        let Some(canonical_z) = c.wrap().z(wz) else { continue; };
        let plane = if dir.0 > 0 { wx as f64 * v } else if dir.0 < 0 { (wx + 1) as f64 * v }
            else if dir.1 > 0 { wz as f64 * v } else { (wz + 1) as f64 * v };
        let along = if dir.0 != 0 { a.pose.x } else { a.pose.z };
        if (plane - along).abs() > shape.r + PRESSED_M { continue; }
        let wx = wx.rem_euclid(i64::from(c.width));
        if let Some(face) = (lo..=hi).find_map(|y| {
            if y < 0 || y >= i64::from(c.height) || !view.is_solid(wx, y as u32, canonical_z) {
                return None;
            }
            let face = VineFace::new(wx as u32, y as u32, canonical_z, face_dir);
            fv.cover.face(face).map(|_| face)
        }) {
            return Some(face);
        }
    }
    None
}

/// The cell rows a body standing on `base` spans.
fn body_rows(base: f64, shape: Shape, v: f64) -> (i64, i64) {
    let lo = flight::row_at(base, v);
    let hi = (((base + shape.h - EPS) / v).floor() as i64).max(lo);
    (lo, hi)
}

/// The covered face of `face`'s wall nearest the body's middle in the rows it spans, if
/// any: what a vine climber holds.
fn vine_hold(view: &VoxelView<'_>, fv: &FloraView<'_>, face: VineFace, base: f64, shape: Shape) -> Option<VineFace> {
    let v = view.config.voxel_m;
    let (lo, hi) = body_rows(base, shape, v);
    let mid = ((base + 0.5 * shape.h) / v).floor() as i64;
    let mut best: Option<(i64, VineFace)> = None;
    for y in lo..=hi {
        if y < 0 || y >= i64::from(view.config.height) || !view.is_solid(i64::from(face.x), y as u32, face.z) {
            continue;
        }
        let f = VineFace::new(face.x, y as u32, face.z, face.dir);
        if fv.cover.face(f).is_some() && best.is_none_or(|(d, _)| (y - mid).abs() < d) {
            best = Some(((y - mid).abs(), f));
        }
    }
    best.map(|(_, f)| f)
}

/// Whether the column under `(x, z)` is clear of solid over a body standing on `base`.
fn room_over(view: &VoxelView<'_>, x: f64, z: f64, base: f64, shape: Shape) -> bool {
    let c = view.config;
    let v = c.voxel_m;
    let cz = (z / v).floor();
    if !(0.0..f64::from(c.depth)).contains(&cz) {
        return false;
    }
    let cx = ((x / v).floor() as i64).rem_euclid(i64::from(c.width));
    let (lo, hi) = body_rows(base, shape, v);
    if lo < 0 || hi >= i64::from(c.height) {
        return false;
    }
    !view.solid_in(cx, cz as u32, lo as u32, hi as u32)
}

/// The heading pointing out of a wall face, away from it.
fn away_from(face: VineFace) -> f64 {
    match face.dir {
        FaceDir::NegX => heading_of((-1, 0)),
        FaceDir::PosX => heading_of((1, 0)),
        FaceDir::NegZ => heading_of((0, -1)),
        _ => heading_of((0, 1)),
    }
}

/// **Where a glide off a covered face starts** (PACK-TUNE): the body moved straight out from
/// the face until its footprint clears the wall by [`PRESSED_M`], heading away from it; `None`
/// when that point is itself blocked (the body stays and climbs down).
fn off_face(view: &VoxelView<'_>, s: Shape, a: &Animal, face: VineFace) -> Option<crate::Pose> {
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let want = s.r + PRESSED_M;
    let (mut x, mut z) = (a.pose.x, a.pose.z);
    match face.dir {
        FaceDir::NegX => {
            let wall = face.x as f64 * v;
            let gap = ring.delta((x, 0.0), (wall, 0.0)).0;
            x = (x - (want - gap).max(0.0)).rem_euclid(ring.x_m);
        }
        FaceDir::PosX => {
            let wall = (face.x + 1) as f64 * v;
            let gap = -ring.delta((x, 0.0), (wall, 0.0)).0;
            x = (x + (want - gap).max(0.0)).rem_euclid(ring.x_m);
        }
        FaceDir::NegZ if ring.z_m > 0.0 => {
            let gap = ring.delta((0.0, z), (0.0, face.z as f64 * v)).1;
            z -= (want - gap).max(0.0);
        }
        FaceDir::PosZ if ring.z_m > 0.0 => {
            let gap = -ring.delta((0.0, z), (0.0, (face.z + 1) as f64 * v)).1;
            z += (want - gap).max(0.0);
        }
        FaceDir::NegZ => z = z.min(face.z as f64 * v - want),
        _ => z = z.max((face.z + 1) as f64 * v + want),
    }
    if ring.z_m > 0.0 { z = ring.canon(x, z)?.1; }
    let from = crate::Pose { x, z, heading_rad: away_from(face), ..a.pose };
    (!flight::blocked(view, s, x, z, a.pose.y_m)).then_some(from)
}

/// Whether two covered faces are on the same wall column and side (any height).
fn same_wall(f: VineFace, g: VineFace) -> bool {
    f.x == g.x && f.z == g.z && f.dir == g.dir
}

/// The heading pointing into a wall face.
fn into_face(face: VineFace) -> f64 {
    (away_from(face) + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
}

fn set_mode(a: &mut Animal, mode: MobilityMode, perch: Option<Perch>, down: bool) {
    a.mobility.mode = mode;
    a.mobility.perch = perch;
    a.mobility.falling = down;
    a.mobility.climb = None;
}

fn start_glide(fauna: &mut crate::live::Cx<'_>, i: usize, forced: bool) {
    set_mode(&mut fauna.animals[i], MobilityMode::Glide, None, false);
    if forced {
        fauna.ledger_mut().glides_forced += 1;
    } else {
        fauna.ledger_mut().glides += 1;
    }
}

fn stand_perch(kind: PerchKind, site: Site, layer: &StandLayer) -> Perch {
    Perch {
        kind,
        anchor: PerchAnchor::Stand {
            site,
            layer: flight::foliage_layer_index(layer),
        },
    }
}

/// **ACT-LANE: whether [`glider_act`] may scan for a catch** ([`super::prey_in_capsule`]) for
/// `a` as the act begins: a catching glider awake on its feet, or perched with a due bite it
/// wants, with no fruit in its mouth's reach. The act's motion pass scans for it then
/// ([`super::PreyPlan`]); a scan this misses is made in the lane.
pub(super) fn catch_scan(view: &VoxelView<'_>, fv: &FloraView<'_>, a: &Animal, phys: &crate::FounderPhysiology) -> bool {
    let Some(founder) = a.founder else { return false };
    phys.catch_bellwings
        && phys.active_hunter().is_some()
        && a.state != State::Asleep
        && match a.mobility.mode {
            MobilityMode::Ground => true,
            MobilityMode::Perched => {
                a.age_ticks % founder.manifest().cadence_ticks() == 0 && a.founder_state.held.feed > 0.0 && a.eating
            }
            _ => false,
        }
        && glider_fruit_in_reach(view, fv, a, phys).is_none()
}

/// **One glider's tick** (F3), in place of a walker's act. The module doc has the rules.
/// `prey`: its catch's capsule scan when the motion pass made it ([`catch_scan`]); `None`
/// scans here.
#[allow(clippy::too_many_arguments)]
pub(super) fn glider_act(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    seed: u64,
    tick: u64,
    sky: &Sky,
    hits: &mut Vec<Hit>,
    glider: Glider,
    i: usize,
    prey: Option<Option<u64>>,
) {
    let founder = fauna.animals[i].founder.expect("a founder body");
    let asleep = fauna.animals[i].state == State::Asleep;
    let mode = fauna.animals[i].mobility.mode;
    if mode == MobilityMode::Ground {
        if asleep {
            fauna.ledger_mut().founder_ticks_by_founder[founder.index()] += 1;
            crate::gait::rest(fauna, i, founder);
            return;
        }
        ground_tick(fauna, view, flora, seed, tick, glider, i, hits, prey);
        // ECO-INT: on its feet at a vine's leafy face it looks at what the vine holds.
        crate::treecheck::note(fauna, i, view, &flora.view());
        return;
    }
    fauna.ledger_mut().founder_ticks_by_founder[founder.index()] += 1;
    // GAIT: off its feet it does not sprint, and rests.
    crate::gait::rest(fauna, i, founder);
    let phys = *fauna.config.founder(founder);
    let manifest = fauna.config.body_manifest(founder, fauna.animals[i].body);
    let due = fauna.animals[i].age_ticks % founder.manifest().cadence_ticks() == 0;
    let mut held = fauna.animals[i].founder_state.held;
    if mode == MobilityMode::Perched && !asleep && phys.catch_bellwings {
        if let Some(h) = phys.active_hunter() {
            match fauna.animals[i].strike {
                Some(s) if s.phase != super::StrikePhase::Recovery => {
                    super::strike_tick(fauna, i, view, &phys, h, seed, tick, hits);
                    return;
                }
                Some(mut s) => {
                    s.ticks_left = s.ticks_left.saturating_sub(1);
                    fauna.animals[i].strike = (s.ticks_left > 0).then_some(s);
                }
                None => {}
            }
            let g = phys.body_at(fauna.animals[i].body);
            if due
                && held.feed > 0.0
                && fauna.animals[i].eating
                && fauna.animals[i].strike.is_none()
                && super::glider_fruit_in_reach(view, &flora.view(), &fauna.animals[i], &phys).is_none()
            {
                if let Some(prey) = prey.unwrap_or_else(|| super::prey_in_capsule(fauna, i, view, &g, &h)) {
                    super::start_strike(fauna, i, prey);
                    return;
                }
            }
        }
    }
    {
        let pc = &fauna.config.predation;
        held.forward *= (1.0 - pc.wound_slow * fauna.animals[i].wound).clamp(0.0, 1.0);
    }
    match mode {
        MobilityMode::Glide => glide_tick(fauna, view, flora, &phys, &manifest, glider, held, i),
        MobilityMode::Climb => climb_tick(fauna, view, flora, sky, &phys, &manifest, held, due, i),
        MobilityMode::Perched => perched_tick(fauna, view, flora, sky, &phys, &manifest, glider, held, due, asleep, i),
        // A glider has no other mode; anything else walks.
        _ => set_mode(&mut fauna.animals[i], MobilityMode::Ground, None, false),
    }
    // Off the ground its support face is the one below it.
    let a = &mut fauna.animals[i];
    if a.mobility.mode != MobilityMode::Ground
        && let Some(site) = flight::support_below(view, a.pose.x, a.pose.z, a.pose.y_m + EPS)
    {
        a.site = site;
    }
    // NUTS: in a host's crown it sees what the host holds, hungry or not, every tick it is
    // there (a perch may last a tick before it glides off).
    crate::treecheck::note(fauna, i, view, &flora.view());
}

/// On the ground: the walker's act, then a stem, a vine or an edge.
#[allow(clippy::too_many_arguments)]
fn ground_tick(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    seed: u64,
    tick: u64,
    glider: Glider,
    i: usize,
    hits: &mut Vec<Hit>,
    prey: Option<Option<u64>>,
) {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::GliderGround);
    let founder = fauna.animals[i].founder.expect("a founder body");
    let phys = *fauna.config.founder(founder);
    let manifest = fauna.config.body_manifest(founder, fauna.animals[i].body);
    let due = fauna.animals[i].age_ticks % founder.manifest().cadence_ticks() == 0;
    let held = fauna.animals[i].founder_state.held;
    let before = fauna.animals[i].pose;
    // Fruit remains this module's bite; only a reachable catch or carcass goes through
    // the walker's existing strike/meal machinery.
    let geometry = phys.body_at(fauna.animals[i].body);
    let catch = phys.catch_bellwings
        && super::glider_fruit_in_reach(view, &flora.view(), &fauna.animals[i], &phys).is_none()
        && phys.active_hunter().is_some_and(|h| {
            prey.unwrap_or_else(|| super::prey_in_capsule(fauna, i, view, &geometry, &h)).is_some()
                || crate::hunt::mouth_on_carcass(&fauna.remains, view, &fauna.animals[i], &geometry, phys.dead_left(founder))
        });
    fauna.animals[i].founder_state.held.feed = if catch { held.feed } else { 0.0};
    founder_act(fauna, i, view, flora, seed, tick, hits);
    fauna.animals[i].founder_state.held.feed = held.feed;
    if fauna.animals[i]
        .strike
        .is_some_and(|s| s.phase != super::StrikePhase::Recovery)
    {
        return;
    }
    let v = view.config.voxel_m;
    {
        let a = &mut fauna.animals[i];
        a.pose.y_m = crate::surface_m(a.site.y, v);
    }
    if held.forward > 0.0 {
        let fv = flora.view();
        let a = fauna.animals[i];
        let s = shape(&phys, a.body);
        if let Some(site) = stem_touched(view, &fv, &a, s, &glider) {
            let Some((_, high)) = crown_span(&fv, site) else {
                return;
            };
            set_mode(
                &mut fauna.animals[i],
                MobilityMode::Climb,
                Some(stand_perch(PerchKind::CrownTop, site, &high)),
                false,
            );
            fauna.animals[i].state = State::Climbing;
            fauna.ledger_mut().climbs += 1;
            return;
        }
        let ring = view.config.wrap_m();
        let (dx, dz) = ring.delta((before.x, before.z), (a.pose.x, a.pose.z));
        // At most cruise: a sprint the gate refused (winded) is not a blocked walk.
        let asked = held.forward.min(1.0) * manifest.cruise_m_per_s * DT;
        if (dx * dx + dz * dz).sqrt() < 0.5 * asked {
            // SP-STUCK: only a climb that leads somewhere ([`climb_leads`]): to fruit, or over
            // a lip onto a top it is not cornered on (EDGE-2's [`off_graph_exit`] from there).
            let leads = |fauna: &mut crate::live::Cx<'_>, f: VineFace| match climb_leads(view, &fv, &a, f, s, &phys) {
                Some(Lead::Food) => true,
                Some(Lead::Top(x, z, top, site)) => {
                    let mut b = a;
                    (b.pose.x, b.pose.z, b.pose.y_m, b.site) = (x, z, top, site);
                    off_graph_exit(fauna, view, &fv, &b, (0.0, 0.0)) != OffGraph::Cornered
                }
                None => false,
            };
            if let Some(face) = vine_ahead(view, &fv, &a, s).filter(|&f| leads(fauna, f)) {
                let a = &mut fauna.animals[i];
                a.pose.heading_rad = into_face(face);
                set_mode(
                    a,
                    MobilityMode::Climb,
                    Some(Perch {
                        kind: PerchKind::VineFace,
                        anchor: PerchAnchor::Vine(face),
                    }),
                    false,
                );
                a.state = State::Climbing;
                fauna.ledger_mut().climbs += 1;
                return;
            }
            if let Some((x, z)) = glide_off_edge(view, &fv, &a, s, &glider, &phys) {
                let a = &mut fauna.animals[i];
                a.pose.x = x;
                a.pose.z = z;
                start_glide(fauna, i, false);
                fauna.animals[i].state = State::Walking;
                return;
            }
        }
    }
    if due && held.feed > 0.0 && glider_feed(fauna, i, view, flora, &manifest, &phys, held.feed) {
        fauna.animals[i].state = State::Cropping;
    }
}

/// Where a vine climb leads ([`climb_leads`]).
enum Lead {
    /// Past fruit its mouth reaches.
    Food,
    /// Over the lip onto a top: [`mount`]'s `(x, z, the top's height, the top face)`.
    Top(f64, f64, f64, Site),
}

/// **SP-STUCK: where a vine climb up `face` from where body `a` stands leads**: climbing as
/// [`climb_tick`] does (up while the cover holds the rows it spans and its own column has
/// room overhead), while it wants food past fruit its mouth reaches
/// ([`flight::fruit_in_reach`]: a vine face in fruit is eaten from a cling), else over the
/// lip where the climb stops ([`mount`], the clearance its disc needs on the top); `None`: it
/// clings there and comes back down. A stalled step at a covered riser it could not top
/// started a climb, a cling under a shelf its disc did not fit, and a slide back down, every
/// few seconds for hours; one it could top put it on a shelf it could not leave (seedporters
/// on a terraced vine slope, branch s3, 2026-10-11).
fn climb_leads(view: &VoxelView<'_>, fv: &FloraView<'_>, a: &Animal, face: VineFace, s: Shape, phys: &crate::FounderPhysiology) -> Option<Lead> {
    let v = view.config.voxel_m;
    let top = f64::from(view.config.height) * v;
    let food = |b: &Animal| {
        a.eating && {
            let (p, reach) = fruit_mouth(b, phys);
            flight::fruit_in_reach(view, fv, p, reach, None).is_some()
        }
    };
    let mut b = *a;
    let mut hold = face;
    while b.pose.y_m < top {
        if food(&b) {
            return Some(Lead::Food);
        }
        // A quarter voxel a probe: finer than the rows the hold and the room are read in.
        let y = b.pose.y_m + 0.25 * v;
        match vine_hold(view, fv, hold, y, s) {
            Some(f) if room_over(view, b.pose.x, b.pose.z, y, s) => {
                b.pose.y_m = y;
                hold = f;
            }
            _ => {
                let (x, z, top, site) = mount(view, fv, b, vine_hold(view, fv, hold, b.pose.y_m, s).unwrap_or(hold), s)?;
                return Some(Lead::Top(x, z, top, site));
            }
        }
    }
    None
}

/// Where a glide off the edge ahead starts: the first point along the heading, up to two
/// radii and a voxel on, where the disc is clear and every floor under it is at least
/// `glide_min_height_m` below the base. `None` when there is no such drop, or the glide
/// from there would end in water deeper than it wades ([`glide_ends_deep`]; roster
/// mechanics fix 1: the end cell decides, not the water it starts out over).
#[allow(clippy::too_many_arguments)]
fn glide_off_edge(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    a: &Animal,
    shape: Shape,
    glider: &Glider,
    phys: &crate::FounderPhysiology,
) -> Option<(f64, f64)> {
    let v = view.config.voxel_m;
    let base = a.pose.y_m;
    let (fx, fz) = a.pose.forward();
    let ring = view.config.wrap_m();
    let n = (((2.0 * shape.r + v) / (0.125 * v)).ceil() as usize).max(1);
    for k in 1..=n {
        let d = k as f64 * 0.125 * v;
        let (x, z) = ((a.pose.x + fx * d).rem_euclid(ring.x_m), a.pose.z + fz * d);
        if flight::blocked(view, shape, x, z, base) {
            return None;
        }
        let Some((top, _, water)) = flight::floor_under(view, shape, x, z, base) else {
            continue;
        };
        if base - (top - water) >= glider.glide_min_height_m - EPS {
            let from = crate::Pose { x, z, ..a.pose };
            return (!glide_ends_deep(view, fv, glider, phys, a.body, from)).then_some((x, z));
        }
    }
    None
}

/// Where a glide comes down ([`glide_motion`]).
#[derive(Clone, Copy, Debug)]
enum GlideEnd {
    /// On the top of a climbable stand's crown layer: `(the stand, the layer)`.
    Crown(Site, StandLayer),
    /// On the floor of its centre column: the face.
    Floor(Site),
    /// Against a covered wall face.
    Vine(VineFace),
}

/// **One gliding tick's motion** on `pose` (its heading already turned): `distance`
/// along the heading through the air, then `fall` down its centre column onto the first
/// crown top of a climbable stand, the floor, or a covered face it is pressed against.
/// The metres it covered and where it came down, if it did. Pure: the glide itself and its
/// prediction ([`glide_end`]) are this one rule.
#[allow(clippy::too_many_arguments)]
fn glide_motion(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    glider: &Glider,
    s: Shape,
    puddle: f64,
    distance: f64,
    fall: f64,
    pose: &mut crate::Pose,
) -> (f64, Option<GlideEnd>) {
    let v = view.config.voxel_m;
    let moved = flight::move_through_air(view, fv, s, f64::INFINITY, puddle, pose, distance, 0.0);
    // The descent, against its centre column.
    let y0 = pose.y_m;
    let floor = floor_at(view, pose.x, pose.z, y0);
    let floor_top = floor.map_or(0.0, |(t, _)| t);
    let y = (y0 - fall).max(floor_top);
    let cz = if view.config.topology.wraps_z() { view.config.wrap().z((pose.z / v).floor() as i64).unwrap() } else { (pose.z / v).floor().clamp(0.0, f64::from(view.config.depth) - 1.0) as u32 };
    let cx = (pose.x / v).floor() as i64;
    let crown = flight::crown_layers_at(view, fv, cx, cz)
        .into_iter()
        .filter_map(|(owner, l)| owner.stand_in().map(|(site, place)| (site, place, l)))
        .filter(|(site, place, _)| fv.stand_in(*site, *place).is_some_and(|st| climbable(fv, st, glider)))
        .map(|(site, _, l)| (site, l))
        .map(|(site, l)| ((l.cell + 1) as f64 * v, site, l))
        .filter(|&(top, _, _)| top < y0 - EPS && top >= y - EPS && top >= floor_top - EPS)
        .max_by(|p, q| p.0.total_cmp(&q.0));
    if let Some((top, site, l)) = crown {
        pose.y_m = top;
        return (moved.distance_m, Some(GlideEnd::Crown(site, l)));
    }
    if let Some((top, site)) = floor.filter(|&(t, _)| y <= t + EPS) {
        pose.y_m = top;
        return (moved.distance_m, Some(GlideEnd::Floor(site)));
    }
    pose.y_m = y;
    let end = flight::vine_contact(view, fv, s, pose.x, pose.z, y).map(GlideEnd::Vine);
    (moved.distance_m, end)
}

/// A glide's per-tick `(distance, fall)` for a lineage cruising at `cruise_m_per_s` (GAIT:
/// `glide_speed_fraction` × the ground cruise, the walk's own reference at every size).
fn glide_pace(glider: &Glider, cruise_m_per_s: f64) -> (f64, f64) {
    let distance = glider.glide_speed_fraction * cruise_m_per_s * DT;
    let fall = if glider.glide_ratio > 0.0 {
        distance / glider.glide_ratio
    } else {
        distance
    };
    (distance, fall)
}

/// **Where a glide from `from` comes down** if its heading holds: [`glide_motion`] tick by
/// tick until it lands. `None` when it never does (a bottomless column).
fn glide_end(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    glider: &Glider,
    phys: &crate::FounderPhysiology,
    body: f64,
    mut from: crate::Pose,
) -> Option<GlideEnd> {
    let s = shape(phys, body);
    let puddle = phys.drown_depth_m(&phys.body_at(body));
    let (distance, fall) = glide_pace(glider, phys.cruise_body_lengths_per_s * phys.adult_length_m);
    if !(fall > 0.0) {
        return None;
    }
    // It falls `fall` a tick until it meets something: never more ticks than its height.
    let cap = (from.y_m.max(0.0) / fall).ceil() as usize + 2;
    for _ in 0..cap {
        if let (_, Some(end)) = glide_motion(view, fv, glider, s, puddle, distance, fall, &mut from) {
            return Some(end);
        }
    }
    None
}

/// **Whether a glide from `from` ends in water deeper than the body wades** (roster
/// mechanics fix 1): only its end cell decides — the floor it comes down on — not the water
/// it crosses. A crown or a covered face is dry.
fn glide_ends_deep(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    glider: &Glider,
    phys: &crate::FounderPhysiology,
    body: f64,
    from: crate::Pose,
) -> bool {
    let wade = phys.wade_depth_m(&phys.body_at(body));
    match glide_end(view, fv, glider, phys, body, from) {
        Some(GlideEnd::Floor(site)) => view.water_depth_m(i64::from(site.x), site.y, site.z) > wade,
        _ => false,
    }
}

/// The heading a glider in the air steers by (roster mechanics fix 1): the one it asks for
/// when that glide ends dry; else the one it holds when that does; else, of 16 headings
/// round the compass, the dry one nearest what it asked for, turned toward at its yaw cap;
/// with none, what it asked for.
#[allow(clippy::too_many_arguments)]
fn steer_dry(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    glider: &Glider,
    phys: &crate::FounderPhysiology,
    a: &Animal,
    asked: f64,
    yaw_step: f64,
) -> f64 {
    let dry = |h: f64| !glide_ends_deep(view, fv, glider, phys, a.body, crate::Pose { heading_rad: h, ..a.pose });
    if dry(asked) {
        return asked;
    }
    let held = a.pose.heading_rad;
    if dry(held) {
        return held;
    }
    let tau = std::f64::consts::TAU;
    let gap = |h: f64| {
        let d = (h - asked).rem_euclid(tau);
        d.min(tau - d)
    };
    let mut best: Option<f64> = None;
    for k in 0..16 {
        let h = f64::from(k) * tau / 16.0;
        if dry(h) && best.is_none_or(|b| gap(h) < gap(b)) {
            best = Some(h);
        }
    }
    let Some(target) = best else {
        return asked;
    };
    let d = (target - held + std::f64::consts::PI).rem_euclid(tau) - std::f64::consts::PI;
    (held + d.clamp(-yaw_step, yaw_step)).rem_euclid(tau)
}

/// One gliding tick.
#[allow(clippy::too_many_arguments)]
fn glide_tick(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    phys: &crate::FounderPhysiology,
    manifest: &crate::Manifest,
    glider: Glider,
    held: Actions,
    i: usize,
) {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::GliderGlide);
    let v = view.config.voxel_m;
    // An introduced glider's perch is resolved on its first tick: a crown top its base
    // rests on at its centre column holds it.
    if fauna.animals[i].mobility.falling {
        fauna.animals[i].mobility.falling = false;
        let fv = flora.view();
        let a = fauna.animals[i];
        let cz = if view.config.topology.wraps_z() { view.config.wrap().z((a.pose.z / v).floor() as i64).unwrap() } else { (a.pose.z / v).floor().clamp(0.0, f64::from(view.config.depth) - 1.0) as u32 };
        let rest = flight::crown_layers_at(view, &fv, (a.pose.x / v).floor() as i64, cz)
            .into_iter()
            .filter_map(|(owner, l)| owner.stand_in().map(|(site, place)| (site, place, l)))
            .filter(|(site, place, _)| fv.stand_in(*site, *place).is_some_and(|st| climbable(&fv, st, &glider)))
            .map(|(site, _, l)| (site, l))
            .find(|(_, l)| (((l.cell + 1) as f64 * v) - a.pose.y_m).abs() <= 1e-6);
        if let Some((site, l)) = rest {
            let a = &mut fauna.animals[i];
            set_mode(a, MobilityMode::Perched, Some(stand_perch(PerchKind::CrownTop, site, &l)), false);
            a.state = State::Resting;
            return;
        }
    }
    let basal = phys.core.maintenance_per_s * fauna.animals[i].body;
    let cost = (glider.glide_cost_factor - 1.0).max(0.0) * basal * DT;
    let (paid, body) = respire(fauna, i, cost, Respiration::Motor);
    fauna.ledger_mut().respired_flight_out += paid;
    let s = shape(phys, fauna.animals[i].body);
    let (distance, fall) = glide_pace(&glider, manifest.cruise_m_per_s);
    let puddle = phys.drown_depth_m(&phys.body_at(fauna.animals[i].body));
    let fv = flora.view();
    let asked = (fauna.animals[i].pose.heading_rad + held.turn * manifest.yaw_cap_rad_per_s * DT)
        .rem_euclid(std::f64::consts::TAU);
    // It steers clear of an end in water deeper than it wades (roster mechanics fix 1).
    let heading = steer_dry(view, &fv, &glider, phys, &fauna.animals[i], asked, manifest.yaw_cap_rad_per_s * DT);
    let (mut core, animals) = fauna.split();
    let a = &mut animals[i];
    a.pose.heading_rad = heading;
    let (moved, end) = glide_motion(view, &fv, &glider, s, puddle, distance, fall, &mut a.pose);
    let landed = end.is_some();
    match end {
        Some(GlideEnd::Crown(site, l)) => {
            set_mode(a, MobilityMode::Perched, Some(stand_perch(PerchKind::CrownTop, site, &l)), false);
            core.ledger_mut().landings_by_perch[PerchKind::CrownTop.index()] += 1;
        }
        Some(GlideEnd::Floor(site)) => {
            a.site = site;
            set_mode(a, MobilityMode::Ground, None, false);
            settle(view, a, phys);
            core.ledger_mut().landings_by_perch[PerchKind::Face.index()] += 1;
        }
        Some(GlideEnd::Vine(face)) => {
            a.pose.heading_rad = into_face(face);
            set_mode(
                a,
                MobilityMode::Climb,
                Some(Perch {
                    kind: PerchKind::VineFace,
                    anchor: PerchAnchor::Vine(face),
                }),
                false,
            );
            core.ledger_mut().landings_by_perch[PerchKind::VineFace.index()] += 1;
        }
        None => {}
    }
    let fb = &mut a.founder_state.feedback;
    fb.attempted_equivalent += distance;
    fb.delivered_equivalent += moved;
    fb.delivered_forward += moved;
    fb.motor_respiration += paid;
    fb.structural_loss += body;
    a.state = if landed && a.mobility.mode == MobilityMode::Perched {
        State::Resting
    } else {
        State::Walking
    };
}

/// A glider come down on the ground stands where a walker can: when its footprint overlaps
/// solid over its face (it came down beside a ledge or in a slot), it steps to the nearest
/// point within two radii, in eight directions, where the footprint is clear over a face
/// at the same height; with none it stays (a walker's own rules then apply).
fn settle(view: &VoxelView<'_>, a: &mut Animal, phys: &crate::FounderPhysiology) {
    let c = view.config;
    let v = c.voxel_m;
    let g = phys.body_at(a.body);
    let r = g.footprint_radius();
    let headroom = g.headroom_voxels(v);
    let y = a.site.y;
    let rows = y + 1..=(y + headroom).min(c.height - 1);
    if body::disc_clear(view, a.pose.x, a.pose.z, r, rows.clone()) {
        return;
    }
    let ring = c.wrap_m();
    for k in 1..=8 {
        let d = 0.25 * r * f64::from(k);
        for j in 0..8 {
            let t = f64::from(j) * std::f64::consts::FRAC_PI_4;
            let (x, z) = ((a.pose.x + d * t.sin()).rem_euclid(ring.x_m), a.pose.z + d * t.cos());
            if !c.topology.wraps_z() && !(z > r && z < f64::from(c.depth) * v - r) {
                continue;
            }
            let (x, z) = if c.topology.wraps_z() { ring.canon(x, z).unwrap() } else { (x, z) };
            let Some((top, site)) = floor_at(view, x, z, a.pose.y_m) else {
                continue;
            };
            if site.y == y && body::disc_clear(view, x, z, r, rows.clone()) {
                a.pose.x = x;
                a.pose.z = z;
                a.pose.y_m = top;
                a.site = site;
                return;
            }
        }
    }
}

/// One climbing tick: up or down a stem or a vine face.
#[allow(clippy::too_many_arguments)]
fn climb_tick(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    sky: &Sky,
    phys: &crate::FounderPhysiology,
    manifest: &crate::Manifest,
    held: Actions,
    due: bool,
    i: usize,
) {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::GliderClimb);
    let v = view.config.voxel_m;
    let down = fauna.animals[i].mobility.falling;
    let effort = if down { 1.0 } else { held.forward.clamp(0.0, 1.0) };
    let s = shape(phys, fauna.animals[i].body);
    let Some(perch) = fauna.animals[i].mobility.perch else {
        start_glide(fauna, i, true);
        return;
    };
    // The hold first: a stem with no crown left, or a vine with no cover in reach, lets go.
    let fv = flora.view();
    let a = fauna.animals[i];
    let hold = match perch.anchor {
        PerchAnchor::Stand { site, .. } => crown_span(&fv, site).map(|span| (Some((site, span)), None)),
        PerchAnchor::Vine(face) => {
            let f = vine_hold(view, &fv, face, a.pose.y_m, s);
            // Going down it may slide below the cover to the ground.
            if f.is_some() || down { Some((None, f.or(Some(face)))) } else { None }
        }
        _ => None,
    };
    let Some(hold) = hold else {
        start_glide(fauna, i, true);
        return;
    };
    // Metres along the stem or face this tick: a body holding on without going anywhere
    // (stopped to eat, or sated at a fruiting crown) is not climbing (LOAD-CLIMB).
    let mut went = 0.0;
    if effort > 0.0 {
        let cost = phys.motor_respiration_per_s * fauna.animals[i].body * effort * phys.wall_climb_cost_factor * DT;
        let (paid, body) = respire(fauna, i, cost, Respiration::Motor);
        let rate = phys.climb_speed_fraction * effort * manifest.cruise_m_per_s;
        let step = rate * DT;
        let y0 = fauna.animals[i].pose.y_m;
        let floor = floor_at(view, a.pose.x, a.pose.z, y0).map_or(0.0, |(t, _)| t);
        let fv = flora.view();
        let a = &mut fauna.animals[i];
        let mut moved = 0.0;
        match hold {
            (Some((site, (low, high))), _) => {
                let top = (high.cell + 1) as f64 * v;
                let under = low.cell as f64 * v - s.h;
                if down {
                    let shelter = sky.downpour && y0 > under + EPS && under >= floor - EPS;
                    let target = if shelter { under } else { floor };
                    let y = (y0 - step).max(target);
                    moved = y0 - y;
                    a.pose.y_m = y;
                    if y <= target + EPS {
                        if shelter {
                            set_mode(a, MobilityMode::Perched, Some(stand_perch(PerchKind::Underside, site, &low)), false);
                        } else {
                            set_mode(a, MobilityMode::Ground, None, false);
                        }
                    }
                } else {
                    let shelter = sky.downpour && y0 <= under + EPS;
                    let (target, kind, layer) = if shelter {
                        (under, PerchKind::Underside, low)
                    } else {
                        (top, PerchKind::CrownTop, high)
                    };
                    let y = (y0 + step).min(target.max(y0));
                    moved = y - y0;
                    a.pose.y_m = y;
                    if y >= target - EPS {
                        a.pose.y_m = target.max(floor);
                        set_mode(a, MobilityMode::Perched, Some(stand_perch(kind, site, &layer)), false);
                    }
                }
            }
            (None, Some(face)) => {
                if down {
                    let y = (y0 - step).max(floor);
                    moved = y0 - y;
                    a.pose.y_m = y;
                    if y <= floor + EPS {
                        a.pose.heading_rad = away_from(face);
                        set_mode(a, MobilityMode::Ground, None, false);
                    } else if let Some(f) = vine_hold(view, &fv, face, y, s) {
                        a.mobility.perch = Some(Perch {
                            kind: PerchKind::VineFace,
                            anchor: PerchAnchor::Vine(f),
                        });
                    }
                } else {
                    let y = y0 + step;
                    match vine_hold(view, &fv, face, y, s) {
                        // Room overhead in its own column (an overhang stops it).
                        Some(f) if room_over(view, a.pose.x, a.pose.z, y, s) => {
                            moved = step;
                            a.pose.y_m = y;
                            a.mobility.perch = Some(Perch {
                                kind: PerchKind::VineFace,
                                anchor: PerchAnchor::Vine(f),
                            });
                        }
                        // The cover (or the room) stops at a lip it reaches: it pulls
                        // itself over and perches on the top (ROOSTS, backlog §12).
                        _ if let Some((x, z, top, site)) = mount(view, &fv, *a, vine_hold(view, &fv, face, y0, s).unwrap_or(face), s) => {
                            moved = (top - y0).max(0.0);
                            a.pose.x = x;
                            a.pose.z = z;
                            a.pose.y_m = top;
                            set_mode(
                                a,
                                MobilityMode::Perched,
                                Some(Perch {
                                    kind: PerchKind::Face,
                                    anchor: PerchAnchor::Face(site),
                                }),
                                false,
                            );
                        }
                        // The cover (or the room) stops: it clings where it is.
                        _ => {
                            let f = vine_hold(view, &fv, face, y0, s).unwrap_or(face);
                            set_mode(
                                a,
                                MobilityMode::Perched,
                                Some(Perch {
                                    kind: PerchKind::VineFace,
                                    anchor: PerchAnchor::Vine(f),
                                }),
                                false,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
        let fb = &mut a.founder_state.feedback;
        fb.attempted_equivalent += step;
        fb.delivered_equivalent += moved;
        fb.delivered_forward += moved;
        fb.structural_loss += body;
        fb.motor_respiration += paid;
        went = moved;
    }
    let fed = due && held.feed > 0.0 && glider_feed(fauna, i, view, flora, manifest, phys, held.feed);
    let a = &mut fauna.animals[i];
    // As a walker's: Climbing or Walking only for a tick it went somewhere, else Resting
    // (the stand still counts as climbing time by its mode).
    a.state = match (fed, a.mobility.mode) {
        (true, _) => State::Cropping,
        (false, _) if went <= 0.0 => State::Resting,
        (false, MobilityMode::Climb) => State::Climbing,
        (false, MobilityMode::Ground) => State::Walking,
        _ => State::Resting,
    };
}

/// One perched tick.
#[allow(clippy::too_many_arguments)]
fn perched_tick(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    sky: &Sky,
    phys: &crate::FounderPhysiology,
    manifest: &crate::Manifest,
    glider: Glider,
    held: Actions,
    due: bool,
    asleep: bool,
    i: usize,
) {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::GliderPerched);
    let s = shape(phys, fauna.animals[i].body);
    let puddle = phys.drown_depth_m(&phys.body_at(fauna.animals[i].body));
    let a = fauna.animals[i];
    if !flight::perch_holds(view, &flora.view(), &a, s, puddle) {
        start_glide(fauna, i, true);
        return;
    }
    if asleep {
        return;
    }
    let Some(perch) = a.mobility.perch else {
        start_glide(fauna, i, true);
        return;
    };
    // A downpour sends a crown-top perch down under its crown.
    if sky.downpour
        && perch.kind == PerchKind::CrownTop
        && let PerchAnchor::Stand { site, .. } = perch.anchor
        && let Some((low, _)) = crown_span(&flora.view(), site)
    {
        let under = low.cell as f64 * view.config.voxel_m - s.h;
        let floor = floor_at(view, a.pose.x, a.pose.z, a.pose.y_m).map_or(0.0, |(t, _)| t);
        if under >= floor - EPS && under < a.pose.y_m - EPS {
            fauna.animals[i].mobility.mode = MobilityMode::Climb;
            fauna.animals[i].mobility.falling = true;
            fauna.animals[i].state = State::Climbing;
            return;
        }
    }
    if held.forward > 0.0 {
        let floor = floor_at(view, a.pose.x, a.pose.z, a.pose.y_m).map_or(0.0, |(t, _)| t);
        let high = a.pose.y_m - floor >= glider.glide_min_height_m - EPS;
        // A glide that would end in water deeper than it wades is refused, as a refused
        // walk is (roster mechanics fix 1): nothing delivered of what it asked, so its
        // heuristic's escape turns it; a wall face's perch climbs down instead.
        let refused = |fauna: &mut crate::live::Cx<'_>| {
            let asked = held.forward * manifest.cruise_m_per_s * DT;
            let a = &mut fauna.animals[i];
            a.founder_state.feedback.attempted_equivalent += asked;
            a.state = State::Resting;
        };
        match perch.anchor {
            PerchAnchor::Vine(face) => {
                // PACK-TUNE, the glide loop: a body on a face hangs with its footprint in the
                // wall's columns, so a glide begun where it hangs is blocked in place, falls,
                // is pressed against the same face and climbs it again (49,704 glides in
                // GAIT's s4). It leaves from a point clear of the wall, as a glide off an
                // edge does, and only for a glide that does not come back to this face.
                let fv = flora.view();
                let from = off_face(view, s, &a, face).filter(|&from| {
                    !glide_ends_deep(view, &fv, &glider, phys, a.body, from)
                        && !matches!(glide_end(view, &fv, &glider, phys, a.body, from),
                            Some(GlideEnd::Vine(f)) if same_wall(f, face))
                });
                if high && let Some(from) = from {
                    fauna.animals[i].pose = from;
                    start_glide(fauna, i, false);
                } else {
                    if high {
                        refused(fauna);
                    }
                    let m = &mut fauna.animals[i].mobility;
                    m.mode = MobilityMode::Climb;
                    m.falling = true;
                }
            }
            PerchAnchor::Stand { .. } => {
                // On a crown it turns as it asks, then goes.
                let heading = (a.pose.heading_rad + held.turn * manifest.yaw_cap_rad_per_s * DT)
                    .rem_euclid(std::f64::consts::TAU);
                fauna.animals[i].pose.heading_rad = heading;
                let from = crate::Pose {
                    heading_rad: heading,
                    ..a.pose
                };
                if high {
                    if glide_ends_deep(view, &flora.view(), &glider, phys, a.body, from) {
                        refused(fauna);
                        return;
                    }
                    start_glide(fauna, i, false);
                } else {
                    // Down from a crown top; on up from under a crown.
                    let m = &mut fauna.animals[i].mobility;
                    m.mode = MobilityMode::Climb;
                    m.falling = perch.kind != PerchKind::Underside;
                }
            }
            // On a ledge top (ROOSTS) it stands up and walks.
            PerchAnchor::Face(_) => set_mode(&mut fauna.animals[i], MobilityMode::Ground, None, false),
            _ => start_glide(fauna, i, true),
        }
        if fauna.animals[i].state != State::Resting || fauna.animals[i].mobility.mode != MobilityMode::Perched {
            fauna.animals[i].state = State::Walking;
        }
        return;
    }
    // At rest it may turn on a crown (a wall face holds its heading), and eat.
    if !matches!(perch.anchor, PerchAnchor::Vine(_)) {
        let a = &mut fauna.animals[i];
        a.pose.heading_rad =
            (a.pose.heading_rad + held.turn * manifest.yaw_cap_rad_per_s * DT).rem_euclid(std::f64::consts::TAU);
    }
    let fed = due && held.feed > 0.0 && glider_feed(fauna, i, view, flora, manifest, phys, held.feed);
    fauna.animals[i].state = if fed { State::Cropping } else { State::Resting };
}

/// **A fruit bite** (F3, §3.7): the gut's bite from [`glider_fruit_in_reach`], booked
/// eaten whole, its seed share into the gut seed lots and the rest into the stomach's
/// fruit pool. Only while the eating latch is on.
fn glider_feed(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    effort: f64,
) -> bool {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::GliderFeed);
    if !fauna.animals[i].eating {
        return false;
    }
    let Some((source, stock, place)) = glider_fruit_source(view, &flora.view(), &fauna.animals[i], phys) else {
        // LARVA: no fruit at the mouth, so the larvae of a host it holds or touches.
        return glider_larva_feed(fauna, i, view, flora, manifest, phys, effort);
    };
    // SP-PROTEIN: larvae at the same mouth share the bite with the fruit, each in proportion
    // to what it holds there, as a vine bite draws on every fruiting face in reach (VINE-C).
    // It was fruit first: on a fruiting vine, its own larvae were never eaten.
    let larvae = glider_larva_in_reach(fauna, view, &flora.view(), &fauna.animals[i], phys).map_or(0.0, |(_, s)| s);
    if larvae > 0.0 && stock > 0.0 {
        let share = larvae / (larvae + stock);
        let ate_larvae = glider_larva_feed(fauna, i, view, flora, manifest, phys, effort * share);
        let ate_fruit = glider_fruit_bite(fauna, i, view, flora, manifest, phys, effort * (1.0 - share), (source, place), stock);
        return ate_larvae || ate_fruit;
    }
    glider_fruit_bite(fauna, i, view, flora, manifest, phys, effort, (source, place), stock)
}

/// The fruit share of a bite at `effort` from `source` holding `stock` ([`glider_feed`]).
/// A stand source is the stand in `place` on its site (STILL-REST-4: the one the mouth
/// found, which may be a recruit beneath the face's top plant).
#[allow(clippy::too_many_arguments)]
fn glider_fruit_bite(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    effort: f64,
    (source, place): (Bloom, cubarium_voxel_flora::FaceLayer),
    stock: f64,
) -> bool {
    let founder = fauna.animals[i].founder.expect("a founder body");
    // FORAGE-LEAVE: what this crown or vine offers the mouth; a crown is the stand the
    // fruit search would walk back to.
    let key = match source {
        Bloom::Stand(site) => flora.view().stand_in(site, place).map(|s| s.id),
        Bloom::Vine(_) => None,
    };
    // FRUIT-BUNCH (Wrysk 2026-12-07: clustered, "animals ... can get bigger handfuls"): a bite
    // at a vine bunch is `bunch_handful` ordinary bites, within the gut's room; the take below
    // gets no more than the bunch holds.
    let handful = match source {
        Bloom::Stand(_) => 1.0,
        Bloom::Vine(_) => flora.config().latticevine.bunch_handful.max(0.0),
    };
    // BUNCH-FIX: a bunch no handful can take from offers nothing, as an empty one, so the
    // giving-up layer moves the body on.
    let offered = if handful > 0.0 { stock } else { 0.0 };
    super::forage::note_bite(fauna, i, phys, Food::Fruit, manifest.controller_period_s, effort, offered, key);
    let bite = gut_bite(&fauna.animals[i], phys, Food::Fruit, manifest.controller_period_s, effort * handful, stock);
    // NUTS: a stand's fruit is bitten at its species' handling (a nut, opened, is slower to
    // eat than pulp); and its seeds ride in the gut only when the species' do.
    let (handling, seeds_ride) = match source {
        Bloom::Stand(site) => {
            let fv = flora.view();
            fv.stand_in(site, place).map_or((1.0, true), |s| {
                let sc = fv.config.species(s.species);
                (sc.fruit_handling.clamp(0.0, 1.0), sc.fruit_seeds_in_gut)
            })
        }
        Bloom::Vine(_) => (1.0, true),
    };
    let bite = handling * bite;
    if !(bite > 0.0) {
        return false;
    }
    let (plant, src_site) = match source {
        Bloom::Stand(site) => (
            flora.view().stand_in(site, place).map(|s| SeedPlant::Stand(s.species)),
            site,
        ),
        Bloom::Vine(face) => (
            Some(SeedPlant::Latticevine),
            flight::support_below(view, (f64::from(face.x) + 0.5) * view.config.voxel_m, (f64::from(face.z) + 0.5) * view.config.voxel_m, f64::from(face.y) * view.config.voxel_m)
                .unwrap_or(fauna.animals[i].site),
        ),
    };
    // VINE-C: a bite at a vine draws on every fruiting face in the mouth's reach, each in
    // proportion to what it holds (the stock read above is their sum).
    let taken = match source {
        Bloom::Stand(site) => flora.take_stand_fruit_in(site, place, bite),
        Bloom::Vine(_) => {
            let (p, reach) = fruit_mouth(&fauna.animals[i], phys);
            let patch: Vec<_> = flight::vine_patch(view, &flora.view(), p, reach, cubarium_voxel_flora::SpurPhase::Fruit)
                .into_iter()
                .map(|r| r.face)
                .collect();
            flora.take_fruit_patch(&patch, bite)
        }
    };
    let Some(taken) = taken else {
        return false;
    };
    let taken = fauna.ledger_mut().book_eaten(taken, Food::Fruit);
    // COLONIST-BODY: a hand picker's fruit is in its lineage's food books as a walker's
    // mouth bites are (`ingest_bite`); a glider's fruit keeps its own books below.
    if hand_picker(phys) {
        fauna.ledger_mut().eaten_by_founder_food[founder.index()][Food::Fruit.index()] += taken.organic;
    }
    let k = match source {
        Bloom::Stand(_) => 0,
        Bloom::Vine(_) => 1,
    };
    fauna.ledger_mut().fruit_eaten_by_source[k] += taken.organic;
    fauna.ledger_mut().fruit_bites_by_source[k] += 1;
    if let Some(SeedPlant::Stand(sp)) = plant {
        fauna.ledger_mut().bites_by_plant[sp.index()] += 1;
        fauna.ledger_mut().eaten_by_plant[sp.index()] += taken.organic;
        fauna.ledger_mut().fruit_eaten_by_plant[sp.index()] += taken.organic;
    }
    // The seeds ride in the gut: their share of all three currencies.
    let rest = match (phys.gut_seeds, plant) {
        (Some(gut), Some(plant)) if gut.seeds_per_fruit_organic > 0.0 && seeds_ride => {
            let f = gut.seeds_per_fruit_organic.clamp(0.0, 1.0);
            let seeds = Taken {
                organic: f * taken.organic,
                mineral: f * taken.mineral,
                energy: f * taken.energy,
            };
            let transit = cubarium_voxel::ticks_at_least_one(gut.gut_transit_s);
            let now = fauna.tick;
            stow_seeds(&mut fauna.animals[i], plant, seeds, src_site, now, transit);
            Taken {
                organic: taken.organic - seeds.organic,
                mineral: taken.mineral - seeds.mineral,
                energy: taken.energy - seeds.energy,
            }
        }
        _ => taken,
    };
    let l = fauna.ledger_mut();
    l.bites_by_founder[founder.index()] += 1;
    l.bites_by_founder_food[founder.index()][Food::Fruit.index()] += 1;
    swallow(fauna, i, Food::Fruit, rest);
    true
}

/// **The larvae a glider's mouth reaches** (LARVA §4): a vaulttree host's when it is perched
/// in that crown, or climbing its stem with its mouth up in the crown's band; else a vine
/// host's on any leafy face of that vine within its mouth's reach (the fruit mouth's point
/// and reach). Only larvae it would see ([`crate::larva::visible`]). `(the host, its hatched
/// larvae's tissue)`.
pub(crate) fn glider_larva_in_reach(
    fauna: &(impl crate::live::AsSee + ?Sized),
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    a: &Animal,
    phys: &crate::FounderPhysiology,
) -> Option<(crate::larva::LarvaHost, f64)> {
    let fauna = &fauna.see();
    if !phys.eating_diet().eats(Food::Larva) || fauna.larvae.is_empty() {
        return None;
    }
    let (p, reach) = fruit_mouth(a, phys);
    if let (
        MobilityMode::Perched | MobilityMode::Climb,
        Some(Perch { anchor: PerchAnchor::Stand { site, .. }, .. }),
    ) = (a.mobility.mode, a.mobility.perch)
        && let Some(stand) = fv.stand_at(site)
        && let Some((_, stock)) = crate::larva::visible(fauna, crate::larva::LarvaHost::Stand(stand.id))
    {
        let in_band = a.mobility.mode == MobilityMode::Perched
            || crate::larva::crown_band(fv, stand).is_some_and(|(low, _)| p.1 + reach >= low);
        if in_band {
            return Some((crate::larva::LarvaHost::Stand(stand.id), stock));
        }
    }
    let mut near = flight::vine_faces_within(view, fv, p, p, reach, |c| (c.leafiness > 0.0).then_some(0.0));
    near.sort_by(|x, y| x.d.total_cmp(&y.d).then(x.face.cmp(&y.face)));
    let vine = near.into_iter().find_map(|r| {
        let host = crate::larva::LarvaHost::Vine(fv.cover.face(r.face)?.owner);
        crate::larva::visible(fauna, host).map(|(_, stock)| (host, stock))
    });
    if vine.is_some() {
        return vine;
    }
    // RS-RIMLING: on the ground, the young on a low host its mouth reaches.
    if a.mobility.mode == MobilityMode::Ground {
        return ground_larva_in_reach(fauna, view, fv, p, reach);
    }
    None
}

/// **The young on a low host a grounded mouth reaches** (RS-RIMLING, plan §2 "Eaters": the
/// seedporter takes exposed young on reachable low field patches, and on any stand): on the
/// support face under the mouth `p` (within `reach` of its surface), a stand whose lowest leaves
/// come within `reach` of the mouth, else a ground-cover patch of a species growing there. Only
/// young it would see ([`crate::larva::visible`]).
fn ground_larva_in_reach(
    fauna: &crate::live::See<'_>,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    p: (f64, f64, f64),
    reach: f64,
) -> Option<(crate::larva::LarvaHost, f64)> {
    let v = view.config.voxel_m;
    let site = flight::support_below(view, p.0, p.2, p.1 + v)?;
    if p.1 - crate::surface_m(site.y, v) > reach + v {
        return None;
    }
    for s in fv.stands_on(site) {
        if s.place == cubarium_voxel_flora::FaceLayer::Fungus {
            continue;
        }
        let host = crate::larva::LarvaHost::Stand(s.id);
        if crate::larva::crown_band(fv, s).is_some_and(|(low, _)| low <= p.1 + reach)
            && let Some((_, stock)) = crate::larva::visible(fauna, host)
        {
            return Some((host, stock));
        }
    }
    let cell = fv.field.cell_at(site)?;
    for f in crate::Founder::ALL {
        let Some(t) = fauna.config.founder(f).larva else { continue };
        let n = crate::larva::patch_cells(&t, v);
        if n == 0 {
            continue;
        }
        for st in &cell.stocks {
            let host = crate::larva::LarvaHost::Field { anchor: crate::larva::patch_anchor(site, n), species: st.species };
            if let Some((_, stock)) = crate::larva::visible(fauna, host) {
                return Some((host, stock));
            }
        }
    }
    None
}

/// **The vine a glider's mouth is at** (ECO-INT, the tree check's look): the vine of the
/// nearest leafy face within its fruit mouth's reach, as [`glider_larva_in_reach`] reads it.
pub(crate) fn leafy_vine_in_reach<'a>(
    view: &VoxelView<'_>,
    fv: &FloraView<'a>,
    a: &Animal,
    phys: &crate::FounderPhysiology,
) -> Option<crate::treecheck::Host<'a>> {
    let (p, reach) = fruit_mouth(a, phys);
    let mut near = flight::vine_faces_within(view, fv, p, p, reach, |c| (c.leafiness > 0.0).then_some(0.0));
    near.sort_by(|x, y| x.d.total_cmp(&y.d).then(x.face.cmp(&y.face)));
    let cover: &'a cubarium_voxel_flora::Cover = fv.cover;
    let face = cover.face(near.first()?.face)?;
    Some(crate::treecheck::Host::Vine(cover.vine(face.owner)?, face))
}

/// **A larva bite** (LARVA §4, the twin of [`glider_feed`]): the gut's bite of the larvae
/// its mouth reaches ([`glider_larva_in_reach`]) at [`crate::FounderPhysiology::larva_bite_half_stock`],
/// out of the field's oldest cohorts first ([`crate::larva::take_larvae`]), into the stomach's
/// larva pool: insect flesh at its tissue mineral and energy. Only while the eating latch is on.
fn glider_larva_feed(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    effort: f64,
) -> bool {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::EatLarva);
    if !fauna.animals[i].eating {
        return false;
    }
    let founder = fauna.animals[i].founder.expect("a founder body");
    let Some((host, stock)) = glider_larva_in_reach(fauna, view, &flora.view(), &fauna.animals[i], phys) else {
        return false;
    };
    let key = match host {
        crate::larva::LarvaHost::Stand(id) => Some(id),
        crate::larva::LarvaHost::Vine(_) | crate::larva::LarvaHost::Field { .. } => None,
    };
    super::forage::note_bite(fauna, i, phys, Food::Larva, manifest.controller_period_s, effort, stock, key);
    let bite = gut_bite(&fauna.animals[i], phys, Food::Larva, manifest.controller_period_s, effort, stock);
    if !(bite > 0.0) {
        return false;
    }
    let Some((taken, _)) = crate::larva::take_larvae(fauna, host, bite) else {
        return false;
    };
    let l = fauna.ledger_mut();
    l.bites_by_founder[founder.index()] += 1;
    l.bites_by_founder_food[founder.index()][Food::Larva.index()] += 1;
    swallow(fauna, i, Food::Larva, taken);
    true
}

/// Put a meal's seeds in a lot: the newest lot of the same plant and source opened within
/// half the transit, else an empty slot (at most half the slots for one plant), else the
/// newest lot of the same plant. Its due tick moves to this meal's plus the transit.
fn stow_seeds(a: &mut Animal, plant: SeedPlant, seeds: Taken, source: Site, now: u64, transit: u64) {
    let lots = &mut a.gut_seeds.lots;
    let same = |l: &GutSeedLot| l.plant == Some(plant);
    let newest = |lots: &[GutSeedLot], pred: &dyn Fn(&GutSeedLot) -> bool| {
        lots.iter()
            .enumerate()
            .filter(|(_, l)| pred(l))
            .max_by_key(|(_, l)| l.opened_tick)
            .map(|(k, _)| k)
    };
    let joined = newest(lots, &|l| same(l) && l.source == source && now.saturating_sub(l.opened_tick) <= transit / 2);
    let held = lots.iter().filter(|l| same(l)).count();
    let k = joined
        .or_else(|| (held < crate::GutSeedLots::SLOTS / 2).then(|| lots.iter().position(|l| l.plant.is_none())).flatten())
        .or_else(|| newest(lots, &same))
        .or_else(|| lots.iter().position(|l| l.plant.is_none()));
    let Some(k) = k else {
        // Every slot is the other plant's: fold into the newest lot whatever it is (cannot
        // happen with half the slots per plant; kept total so nothing is lost).
        let k = newest(lots, &|_| true).expect("a lot");
        let l = &mut lots[k];
        l.organic += seeds.organic;
        l.mineral += seeds.mineral;
        l.energy += seeds.energy;
        l.due_tick = now + transit;
        return;
    };
    let l = &mut lots[k];
    if l.plant.is_none() {
        *l = GutSeedLot {
            plant: Some(plant),
            organic: 0.0,
            mineral: 0.0,
            energy: 0.0,
            source,
            opened_tick: now,
            due_tick: now + transit,
        };
    }
    l.organic += seeds.organic;
    l.mineral += seeds.mineral;
    l.energy += seeds.energy;
    l.due_tick = now + transit;
}

/// Step 2, after the gut: **every due gut seed lot is voided** at the body's support face
/// — a stand's seeds into its seed bank, a latticevine's into the vine seed bank
/// ([`Flora::deposit_vine_seeds`]) — booked `deposited_*`.
pub(super) fn void_gut_seeds(fauna: &mut FaunaCore, bodies: &mut crate::ecs::Bodies<'_, '_>, flora: &mut Flora, threads: usize) {
    let now = fauna.tick;
    // ECS-S2: each body empties its own due lots; they land in id order (a body's in slot
    // order), as the roster loop landed them.
    let due = bodies.each_body(fauna, threads, |_, a, out: &mut crate::ecs::Emit<'_, (Site, GutSeedLot)>| {
        if a.gut_seeds.is_empty() {
            return;
        }
        for k in 0..crate::GutSeedLots::SLOTS {
            let lot = a.gut_seeds.lots[k];
            if lot.plant.is_none() || lot.due_tick > now {
                continue;
            }
            a.gut_seeds.lots[k] = GutSeedLot::default();
            out.push((a.site, lot));
        }
    });
    let mut fauna = bodies.apply(fauna);
    for (id, (site, lot)) in due {
        let Some(plant) = lot.plant else {
            continue;
        };
        let seeds = Taken {
            organic: lot.organic,
            mineral: lot.mineral,
            energy: lot.energy,
        };
        let banked = match plant {
            SeedPlant::Stand(species) => {
                if flora.deposit_seeds(site, species, seeds.organic, seeds.mineral, seeds.energy) {
                    fauna.ledger_mut().deposited_organic_out += seeds.organic;
                    fauna.ledger_mut().deposited_mineral_out += seeds.mineral;
                    fauna.ledger_mut().deposited_energy_out += seeds.energy;
                    true
                } else {
                    fauna.ledger_mut().book_deposit(flora, site, DepositKind::Litter, seeds);
                    false
                }
            }
            // Roster mechanics fix 3: the vine's own seed bank, by the same path.
            SeedPlant::Latticevine => {
                if flora.deposit_vine_seeds(site, seeds.organic, seeds.mineral, seeds.energy) {
                    fauna.ledger_mut().deposited_organic_out += seeds.organic;
                    fauna.ledger_mut().deposited_mineral_out += seeds.mineral;
                    fauna.ledger_mut().deposited_energy_out += seeds.energy;
                    true
                } else {
                    fauna.ledger_mut().book_deposit(flora, site, DepositKind::Litter, seeds);
                    false
                }
            }
        };
        fauna.ledger_mut().seeds_voided_by_source[plant.source_index()] += seeds.organic;
        fauna.ledger_mut().seed_voids += 1;
        fauna.log_seed_void(SeedVoid {
            tick: now,
            animal: id,
            plant,
            organic: seeds.organic,
            source: lot.source,
            landed: site,
            banked,
        });
    }
}

/// **The roost reflex** (F3; Fable's call on the brief's night and downpour lines): a
/// glider driven by its own heuristic, at its rest hour (and not hungry) or in a downpour,
/// walks to the nearest stand it can climb within `roost_search_m`, climbs it (on to the
/// crown top at night, under the crown in a downpour) and stays perched; `None` leaves its
/// heuristic's actions (nothing to climb in reach, or already perched and not asked to
/// move, or gliding).
pub(super) fn roost_reflex<L: crate::own::Rules + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    sky: &Sky,
) -> Option<Actions> {
    let a = fauna.animal(i);
    let founder = a.founder?;
    let phys = *fauna.layer().core().config.founder(founder);
    let glider = phys.glider?;
    let sleepy = crate::step::off_phase(&fauna.layer(), i, sky.clock_on, sky.daylight) && !a.emergency;
    if !(sleepy || sky.downpour) {
        return None;
    }
    let still = Actions {
        forward: 0.0,
        turn: 0.0,
        feed: 0.0,
    };
    // ROOSTS (backlog §12): at its rest hour, a vaulttree crown, else a vine-climbed ledge
    // top, within its budget, over where it is; on a ledge top it settles there.
    if sleepy && !sky.downpour && matches!(a.mobility.mode, MobilityMode::Ground | MobilityMode::Perched) {
        if let Some(roost) = better_roost(fauna, i, view, fv) {
            if let Some(go) = go_roost(fauna, i, view, fv, roost) {
                return Some(go);
            }
        } else if a.mobility.mode == MobilityMode::Ground && on_ledge_top(fauna, i, view, fv) {
            let site = a.site;
            set_mode(
                fauna.me_mut(i),
                MobilityMode::Perched,
                Some(Perch {
                    kind: PerchKind::Face,
                    anchor: PerchAnchor::Face(site),
                }),
                false,
            );
            return Some(still);
        }
    }
    match a.mobility.mode {
        MobilityMode::Perched => Some(still),
        MobilityMode::Climb if !a.mobility.falling => Some(Actions {
            forward: 1.0,
            ..still
        }),
        MobilityMode::Ground => {
            let safe = refuge_height_m(&fauna.layer().config);
            let cands = stands_within(fauna.layer().core(), view, fv, &a, &glider, glider.roost_search_m, crate::maps::forage::Oracle::Roost, |s| {
                climbable(fv, s, &glider) && safe_crown(fv, s.site, view.config.voxel_m, safe)
            });
            walk_to_stand(fauna, i, view, fv, &cands, glider.roost_search_m, 0.0, crate::Steer::Roost).map(|(go, _)| go)
        }
        _ => None,
    }
}

/// **Where a vine climber pulls itself over the lip** (ROOSTS, backlog §12): the wall
/// column of `face` tops out ([`ledge_lip`]) within the body's height of its highest covered
/// row there, and its disc stands clear on the top somewhere along its heading into the
/// face, within two radii and a voxel. `(x, z, the top's height, the top face)`.
fn mount(view: &VoxelView<'_>, fv: &FloraView<'_>, a: Animal, face: VineFace, s: Shape) -> Option<(f64, f64, f64, Site)> {
    let c = view.config;
    let v = c.voxel_m;
    let (y1, high) = ledge_lip(view, fv, face)?;
    if !mountable(y1, high, s.h, v) {
        return None;
    }
    let site = Site { x: face.x, y: y1 - 1, z: face.z };
    let top = crate::surface_m(site.y, v);
    let ring = c.wrap_m();
    let h = into_face(face);
    let (fx, fz) = (h.sin(), h.cos());
    let n = (((2.0 * s.r + v) / (0.125 * v)).ceil() as usize).max(1);
    (1..=n).find_map(|k| {
        let d = k as f64 * 0.125 * v;
        let (x, z) = ((a.pose.x + fx * d).rem_euclid(ring.x_m), a.pose.z + fz * d);
        if flight::blocked(view, s, x, z, top) {
            return None;
        }
        // Its centre over the top's column.
        let (floor, under) = floor_at(view, x, z, top)?;
        ((floor - top).abs() <= EPS && under == site).then_some((x, z, top, site))
    })
}

/// The lip of `face`'s wall column: the first open row over it, and the highest covered row
/// on that side under it. `None` when the column has no open row over the face, or the top
/// is no support face.
fn ledge_lip(view: &VoxelView<'_>, fv: &FloraView<'_>, face: VineFace) -> Option<(u32, u32)> {
    let c = view.config;
    let x = i64::from(face.x);
    let mut high = face.y;
    let mut y = face.y;
    loop {
        if fv.cover.face(VineFace::new(face.x, y, face.z, face.dir)).is_some() {
            high = y;
        }
        y += 1;
        if y >= c.height {
            return None;
        }
        if !view.is_solid(x, y, face.z) {
            break;
        }
    }
    view.is_support(x, y - 1, face.z).then_some((y, high))
}

/// Whether a body `h` tall clinging at the top of cover row `high` reaches over the lip row
/// `y1`: the lip no higher than its top.
fn mountable(y1: u32, high: u32, h: f64, v: f64) -> bool {
    f64::from(y1) * v <= f64::from(high + 1) * v + h + EPS
}

/// **The roost ledges** (ROOSTS): every wall column side whose latticevine cover runs up to
/// its lip's reach, a support face on top and a foot in front, with no overhang over the
/// front column below the lip; re-read at the teachers' `route_refresh_s`. The
/// body-specific test is [`ledge_fits`].
pub(crate) fn ledges_of(fauna: &mut FaunaCore, view: &VoxelView<'_>, fv: &FloraView<'_>) -> Vec<crate::Ledge> {
    ledges_fresh(fauna, view, fv);
    fauna.ledges.1.clone()
}

/// [`ledges_of`] without the copy: the list re-read into `fauna.ledges` when it is due.
pub(crate) fn ledges_fresh(fauna: &mut FaunaCore, view: &VoxelView<'_>, fv: &FloraView<'_>) {
    if ledges_current(fauna).is_some() {
        return;
    }
    #[cfg(feature = "profile")]
    let at = cubarium_voxel::profile::now();
    let mut faces: Vec<VineFace> = fv.cover.iter().map(|f| f.face).filter(|f| !f.dir.is_underside()).collect();
    faces.sort_unstable_by_key(|f| (f.x, f.z, f.dir, f.y));
    let mut out = Vec::new();
    let mut k = 0;
    while k < faces.len() {
        let f0 = faces[k];
        let mut j = k;
        let mut gap = 0;
        while j + 1 < faces.len() && (faces[j + 1].x, faces[j + 1].z, faces[j + 1].dir) == (f0.x, f0.z, f0.dir) {
            gap = gap.max(faces[j + 1].y - faces[j].y - 1);
            j += 1;
        }
        let high = faces[j].y;
        k = j + 1;
        let Some((y1, lip_high)) = ledge_lip(view, fv, f0) else { continue };
        if lip_high != high {
            continue;
        }
        let Some((fx, _, fz)) = f0.front(view) else { continue };
        // The foot: the first solid down the front column from the lowest cover.
        let Some(fy) = (0..f0.y).rev().find(|&y| view.is_solid(i64::from(fx), y, fz)) else { continue };
        if !view.is_support(i64::from(fx), fy, fz) || view.solid_in(i64::from(fx), fz, fy + 1, y1) {
            continue;
        }
        out.push(crate::Ledge {
            face: f0,
            foot: Site { x: fx, y: fy, z: fz },
            top: Site { x: f0.x, y: y1 - 1, z: f0.z },
            low: f0.y,
            high,
            gap,
        });
    }
    fauna.ledges = (Some(fauna.tick), out);
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::LedgesBuild, at, false);
}

/// **FAUNA-MAPS M1: the roost ledges whose `kind` end (foot or top) lies within `reach_m` of
/// `at`**, in the list's order, off the forage index's ledge blocks (`maps::forage`), when it
/// was built from this read of the list: `Some`; `None` when it was not (the caller then reads
/// the whole list, as before). Every ledge the list holds within that reach is among them,
/// in the same order, so a first-best scan over them picks what it picked over the list.
pub(crate) fn ledges_pick(core: &FaunaCore, view: &VoxelView<'_>, at: (f64, f64), reach_m: f64, kind: crate::maps::forage::Kind) -> Option<Vec<crate::Ledge>> {
    let (tick, list) = (&core.ledges.0, &core.ledges.1);
    let ix = &core.maps.forage;
    if !(core.config.maps.forage && ledges_current(core).is_some() && ix.ledges(view, *tick, list.len())) {
        return None;
    }
    let mut ks = ix.near(at, reach_m, kind);
    ks.sort_unstable();
    Some(ks.into_iter().filter_map(|k| list.get(k as usize).copied()).collect())
}

/// FAUNA-PAR: the roost ledges as [`ledges_of`] would hand them out now without a re-read.
pub(crate) fn ledges_current(fauna: &FaunaCore) -> Option<&[crate::Ledge]> {
    let every = cubarium_voxel::ticks_at_least_one(fauna.config.teachers.route_refresh_s);
    match &fauna.ledges {
        (Some(t), list) if fauna.tick.saturating_sub(*t) < every => Some(list),
        _ => None,
    }
}

/// Whether body shape `s` climbs `l` from its foot onto its top: cover in the rows it spans
/// standing at the foot, no run of uncovered rows it cannot span, the lip within its reach,
/// and the top at least `min_m` over the foot.
fn ledge_fits(l: &crate::Ledge, s: Shape, v: f64, min_m: f64) -> bool {
    let foot = crate::surface_m(l.foot.y, v);
    let (lo, hi) = body_rows(foot, s, v);
    let span = (hi - lo + 1).max(1);
    i64::from(l.low) <= hi
        && i64::from(l.gap) < span
        && mountable(l.top.y + 1, l.high, s.h, v)
        && crate::surface_m(l.top.y, v) - foot >= min_m - EPS
}

/// The key a walk to ledge `l` is shunned by: apart from every stand id.
fn ledge_key(l: &crate::Ledge) -> u64 {
    let d = match l.face.dir {
        FaceDir::PosX => 0,
        FaceDir::NegX => 1,
        FaceDir::PosZ => 2,
        FaceDir::NegZ => 3,
        FaceDir::Down => 4,
    };
    (1 << 63) | (u64::from(l.face.x) << 24) | (u64::from(l.face.z) << 4) | d
}

/// A preferred roost ([`better_roost`]).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Roost {
    /// A vaulttree: `(id, its site)`, walked to by its stem.
    Crown(u64, Site),
    /// A ledge at this distance, `true` walked to on top, `false` climbed from its foot.
    Ledge(f64, crate::Ledge, bool),
}

/// Whether body `i` stands on (or by) the lip of a ledge it could have climbed.
pub(crate) fn on_ledge_top<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>) -> bool {
    let a = fauna.animal(i);
    let Some(founder) = a.founder else { return false };
    let phys = *fauna.layer().core().config.founder(founder);
    let Some(glider) = phys.glider else { return false };
    if glider.roost_budget_m <= 0.0 {
        return false;
    }
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let s = shape(&phys, a.body);
    let safe = refuge_height_m(&fauna.layer().config);
    let on = |list: &[crate::Ledge]| list.iter().any(|l| {
        let (cx, cz) = crate::pack::centre(l.top, v);
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (cx, cz));
        l.top.y == a.site.y && (dx * dx + dz * dz).sqrt() <= s.r + v
            && ledge_fits(l, s, v, glider.roost_ledge_min_m)
            && crate::surface_m(l.top.y, v) - crate::surface_m(l.foot.y, v) > safe
    });
    // FAUNA-MAPS M1: the ledges whose top is within its reach, off the index.
    match fauna.ledges_near(view, fv, (a.pose.x, a.pose.z), s.r + v, crate::maps::forage::Kind::LedgeTop) {
        Some(near) => {
            let got = on(&near);
            if crate::maps::forage::oracle_on() {
                let all = fauna.ledges(view, fv);
                crate::maps::forage::book(crate::maps::forage::Oracle::Roost, on(&all) == got);
            }
            got
        }
        None => on(&fauna.ledges(view, fv)),
    }
}

/// **ROOSTS: a better roost than where it is** (backlog §12, Wrysk 2026-10-08), for a
/// glider at its rest hour: perched in a vaulttree crown it has the best; else the nearest
/// vaulttree it can climb within `roost_budget_m`; else, unless it already perches on a
/// ledge top, the nearest ledge within it its body climbs ([`ledge_fits`]). Each must be on
/// its route graph's component (walked to on top, or to the foot), not given up for
/// pressing, and — den rest's guard — cost the walk at cruise and the climb at the climbing
/// pace no more than `roost_reserve_share` of the reserve over the emergency line. `None`:
/// it stays where it is (or takes today's nearest stand).
pub(crate) fn better_roost<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>) -> Option<Roost> {
    let a = fauna.animal(i);
    let budget = fauna.layer().core().config.founder(a.founder?).glider?.roost_budget_m;
    roost_target(fauna, i, view, fv, budget, true, |_| true)
}

pub(crate) fn roost_target<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, budget: f64, reserve_guard: bool, keep: impl Fn(Site) -> bool) -> Option<Roost> {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::RouteRoost);
    let a = fauna.animal(i);
    let founder = a.founder?;
    let phys = *fauna.layer().core().config.founder(founder);
    let glider = phys.glider?;
    if budget <= 0.0 {
        return None;
    }
    let safe = refuge_height_m(&fauna.layer().config);
    let v = view.config.voxel_m;
    let perched = a.mobility.mode == MobilityMode::Perched;
    let class = match a.mobility.perch.map(|p| p.anchor) {
        Some(PerchAnchor::Stand { site, .. })
            if perched && safe_crown(fv, site, v, safe)
                && a.pose.y_m - crate::surface_m(site.y, v) > safe =>
        {
            0
        }
        Some(PerchAnchor::Face(_)) if perched && on_ledge_top(fauna, i, view, fv) => 1,
        _ => 2,
    };
    if class == 0 {
        return None;
    }
    let ring = view.config.wrap_m();
    let s = shape(&phys, a.body);
    let g = phys.body_at(a.body);
    // Den rest's guard: the trip's cost against a share of the reserve over the emergency
    // line.
    let cruise = (phys.cruise_body_lengths_per_s * g.length_m).max(f64::EPSILON);
    let climb = (phys.climb_speed_fraction * cruise).max(f64::EPSILON);
    let cap = phys.core.reserve_of(a.body);
    let usable = (a.reserve - (1.0 - phys.wake_hunger) * cap).max(0.0);
    let allowance = if reserve_guard { glider.roost_reserve_share.clamp(0.0, 1.0) * usable } else { f64::INFINITY };
    let cost = |walk_m: f64, climb_m: f64| {
        a.body
            * (walk_m / cruise * (phys.core.maintenance_per_s + phys.motor_respiration_per_s)
                + climb_m.max(0.0) / climb
                    * (phys.core.maintenance_per_s + phys.motor_respiration_per_s * phys.wall_climb_cost_factor))
    };
    let shunned = fauna.walk_shunned(a.id, founder);
    let graph = fauna.routes(view, founder);
    let own = (s.r / v).ceil().max(0.0) as u32;
    let from = graph.node_near(a.site, (a.pose.x, a.pose.z), own)?;
    let reach = ((s.r + 0.5 * v) / v).floor().max(1.0) as u32;
    let reachable = |site: Site| {
        graph
            .node_near_where(site, crate::pack::centre(site, v), reach, |f| f.y.abs_diff(site.y) <= 1)
            .is_some_and(|goal| graph.components[goal] == graph.components[from])
    };
    let vault = stands_within(fauna.layer().core(), view, fv, &a, &glider, budget, crate::maps::forage::Oracle::Roost, |st| {
        climbable(fv, st, &glider) && safe_crown(fv, st.site, v, safe)
    });
    for (d, id, site) in vault {
        if shunned.contains(&id) || !keep(site) {
            continue;
        }
        let Some((_, high)) = crown_span(fv, site) else { continue };
        let rise = (high.cell + 1) as f64 * v - crate::surface_m(site.y, v);
        if cost(d, rise) <= allowance && reachable(site) {
            return Some(Roost::Crown(id, site));
        }
    }
    if class == 1 {
        return None;
    }
    let pick = |list: &[crate::Ledge]| {
    let mut best: Option<Roost> = None;
    for &l in list {
        if shunned.contains(&ledge_key(&l)) || !ledge_fits(&l, s, v, glider.roost_ledge_min_m)
            || crate::surface_m(l.top.y, v) - crate::surface_m(l.foot.y, v) <= safe {
            continue;
        }
        let (cx, cz) = crate::pack::centre(l.foot, v);
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (cx, cz));
        let d = (dx * dx + dz * dz).sqrt();
        if d > budget || best.is_some_and(|b| matches!(b, Roost::Ledge(bd, _, _) if bd <= d)) {
            continue;
        }
        let rise = crate::surface_m(l.top.y, v) - crate::surface_m(l.foot.y, v);
        if keep(l.top) && reachable(l.top) && cost(d, 0.0) <= allowance {
            best = Some(Roost::Ledge(d, l, true));
        } else if keep(l.foot) && reachable(l.foot) && cost(d, rise) <= allowance {
            best = Some(Roost::Ledge(d, l, false));
        }
    }
    best
    };
    // FAUNA-MAPS M1: the ledges whose foot is within the budget, off the index, in the list's
    // order (a ledge farther off is passed over by the loop): the same first nearest.
    match fauna.ledges_near(view, fv, (a.pose.x, a.pose.z), budget, crate::maps::forage::Kind::LedgeFoot) {
        Some(near) => {
            let got = pick(&near);
            if crate::maps::forage::oracle_on() {
                let all = fauna.ledges(view, fv);
                crate::maps::forage::book(crate::maps::forage::Oracle::Roost, format!("{:?}", pick(&all)) == format!("{got:?}"));
            }
            got
        }
        None => pick(&fauna.ledges(view, fv)),
    }
}

/// The actions that take body `i` to `roost`: off a perch, toward it (a glide or a climb
/// down); on the ground, its route to the vaulttree's stem, the ledge's top, or the
/// ledge's foot and then into its wall (which climbs it). `None` when it cannot walk there.
fn go_roost<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, roost: Roost) -> Option<Actions> {
    let a = fauna.animal(i);
    let founder = a.founder?;
    let phys = *fauna.layer().core().config.founder(founder);
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let (key, target) = match roost {
        Roost::Crown(id, site) => (id, site),
        Roost::Ledge(_, l, true) => (ledge_key(&l), l.top),
        Roost::Ledge(_, l, false) => (ledge_key(&l), l.foot),
    };
    let (tx, tz) = crate::pack::centre(target, v);
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (tx, tz));
    if a.mobility.mode == MobilityMode::Perched {
        fauna.walking_to(a.id, key, crate::Steer::Roost);
        return Some(walk_toward(&a, dx, dz, 0.0));
    }
    let s = shape(&phys, a.body);
    if let Roost::Ledge(_, l, false) = roost
        && a.site.y == l.foot.y
        && (dx * dx + dz * dz).sqrt() <= s.r + v
    {
        // At the foot: into the vine's wall column from the foot's own column (a vine climb
        // starts only from the column in front of the covered face); beside the foot, onto
        // it first. It steps forward only while its aim lies within half a voxel of its
        // heading, so turning in place never carries it off the foot along the wall.
        fauna.walking_to(a.id, key, crate::Steer::Roost);
        let (ax, az) = if (a.site.x, a.site.z) == (l.foot.x, l.foot.z) {
            let (wx, wz) = crate::pack::centre(Site { x: l.face.x, y: l.face.y, z: l.face.z }, v);
            ring.delta((a.pose.x, a.pose.z), (wx, wz))
        } else {
            (dx, dz)
        };
        return Some(aim_toward(&a, ax, az, 0.5 * v));
    }
    let d = (dx * dx + dz * dz).sqrt();
    let budget = phys.glider?.roost_budget_m;
    walk_to_stand(fauna, i, view, fv, &[(d, key, target)], budget, 0.0, crate::Steer::Roost).map(|(go, _)| go)
}

/// Actions that walk a body at `(dx, dz)` from it: turn toward it and go forward when it
/// is ahead (the roost reflex's steering). On a wall face "ahead" is the way the climb
/// goes ([`travel_forward`]).
pub(super) fn walk_toward(a: &Animal, dx: f64, dz: f64, feed: f64) -> Actions {
    let (fx, fz) = travel_forward(a);
    // Signed angle from the heading to the target: `forward` is (sin h, cos h), so a
    // positive turn (heading up) swings toward +x from +z.
    let cross = fz * dx - fx * dz;
    let dot = fx * dx + fz * dz;
    let angle = cross.atan2(dot);
    Actions {
        forward: if angle.abs() < std::f64::consts::FRAC_PI_2 { 1.0 } else { 0.0 },
        turn: (angle * 2.0).clamp(-1.0, 1.0),
        feed,
    }
}

/// [`walk_toward`] that steps forward only while the target at `(dx, dz)` lies ahead and
/// within `lateral` metres of the heading's line; else it turns in place.
fn aim_toward(a: &Animal, dx: f64, dz: f64, lateral: f64) -> Actions {
    let (fx, fz) = travel_forward(a);
    let cross = fz * dx - fx * dz;
    let dot = fx * dx + fz * dz;
    let mut go = walk_toward(a, dx, dz, 0.0);
    go.forward = if dot > 0.0 && cross.abs() <= lateral { 1.0 } else { 0.0 };
    go
}

/// The way a body's forward effort takes it, as a unit `(x, z)`: its heading's on its feet;
/// on a wall face ([`crate::WallClimb`]) the climb's own direction, up or down (TRAPS: a
/// body climbing down a cliff hangs facing the face, so its heading points back where it
/// came from, and a reflex walk to a target below read it as behind and held still).
fn travel_forward(a: &Animal) -> (f64, f64) {
    match a.mobility.climb {
        Some(c) => (f64::from(c.dir.0), f64::from(c.dir.1)),
        None => a.pose.forward(),
    }
}

/// **The fruit search** (roster mechanics fix 4; Fable's call, 2026-10-02): a glider
/// driven by its own heuristic, on the ground, wanting food (its eating latch on; the
/// old reserve line `seedporter_full_at` is gone) and with no fruit at its
/// mouth, walks to the stem of the nearest stand it can climb that hangs fruit within
/// [`Glider::fruit_search_m`] — the roost reflex's world query over the plant layer, not a
/// sense — and walking into it climbs it. `None` leaves its heuristic's actions. No
/// observation channel carries fruit beyond the cone's 2 m (`design/voxel-senses.md` is
/// unchanged).
///
/// **S2**: a glider whose table is live finds fruit by sight instead ([`fruit_by_sight`]).
///
/// **SP-CRAVE** ([`crate::crave`]): a body craving nitrogen or energy walks to the food in
/// sight worth most to that need per second of walking and eating, not the nearest; one
/// craving nitrogen whose walk would end at plain food (funding less tissue per organic than a
/// check could find) checks a tree first when one is on offer. With no craving, the nearest,
/// as before.
pub(super) fn fruit_reflex(fauna: &mut crate::own::Own<'_>, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, day: bool) -> Option<(Actions, crate::Steer)> {
    let a = *fauna.me;
    let founder = a.founder?;
    let phys = *fauna.config.founder(founder);
    let glider = phys.glider?;
    if a.state == State::Asleep {
        return None;
    }
    // It searches while it wants food (the eating latch; since the minimal gut a fed
    // body's reserve stays near full, so the old reserve line no longer tells).
    if !a.eating {
        return None;
    }
    if glider_fruit_in_reach(view, fv, &a, &phys).is_some() || glider_larva_in_reach(fauna, view, fv, &a, &phys).is_some() {
        return None;
    }
    // A hungry body with no reachable food may cling at an unmountable lip or
    // keep asking a turn that its wall cannot deliver. After the existing
    // re-plan clock without displacement, give this wall's food targets up and
    // leave the perch (a glide or descent); a climber descends directly.
    if matches!(a.mobility.mode, MobilityMode::Climb | MobilityMode::Perched)
        && let Some(Perch { anchor: PerchAnchor::Vine(face), .. }) = a.mobility.perch
    {
        let tc = fauna.config.teachers;
        let bound = if tc.press_replan_s > 0.0 && tc.press_replan_s.is_finite() {
            cubarium_voxel::ticks_at_least_one(tc.press_replan_s)
        } else { return None; };
        if fauna.pressed_now() < bound { return None; }
        let until = fauna.tick.saturating_add(cubarium_voxel::ticks_at_least_one(tc.press_shun_s));
        for cover in fv.cover.iter().filter(|c| same_wall(c.face, face)) {
            fauna.shun_target(a.id, vine_fruit_key(view, cover.face), until);
        }
        if a.mobility.mode == MobilityMode::Climb {
            fauna.me.mobility.falling = true;
        }
        return Some((Actions { forward: 1.0, turn: 0.0, feed: 0.0 }, crate::Steer::Fruit));
    }
    if a.mobility.mode != MobilityMode::Ground { return None; }
    // ECO-INT: a walk to food is for a hungry body with none; one eating a carcass (its
    // catch's meal, which holds it still by day and wins over this walk) has food, so
    // neither the fruit walk nor the tree check runs or touches its aim. SP-OSC: nor for one
    // its catch holds in the wait for a prey in reach (`hunt::catch_waits`).
    if day && (crate::hunt::eating_carrion_here(fauna, i, view) || crate::hunt::catch_waits(fauna, i, view, fv)) {
        return None;
    }
    let fruit = if phys.senses.live {
        fruit_by_sight(fauna, i, view, fv, day)
    } else {
        // SP-CRAVE: craving, by worth ([`crate::crave::worth`]) of each stand's fruit and the
        // larvae it would see there; craving nitrogen, a check before plain fruit.
        let need = crate::crave::cravings(fauna, i).need();
        // NUTS: hidden fruit counts only within its sight of the body's eye.
        let v = view.config.voxel_m;
        let ring = view.config.wrap_m();
        let eye = crate::body_of(&fauna.config, &a)
            .map_or((a.pose.x, a.pose.y_m, a.pose.z), |g| crate::senses::cone_origin(view, &a.pose, a.sense_layer(v), &g));
        // LARVA: a crown's larvae count only within the eater's larva sight, as by sight.
        let larvae = phys.eating_diet().eats(Food::Larva) && !fauna.larvae.is_empty();
        let seen = |s: &cubarium_voxel_flora::Stand| {
            let (dx, dz) = ring.delta((eye.0, eye.2), ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v));
            let my = crate::surface_m(s.site.y, v) + 0.5 * fv.config.species(s.species).crown_height_m_at(s.wood);
            let d3 = dx.hypot(dz).hypot(my - eye.1);
            (s.fruit > 0.0 && fruit_in_sight(fv, s, d3))
                || (larvae && d3 <= phys.larva_sight_m && crate::larva::visible(fauna, crate::larva::LarvaHost::Stand(s.id)).is_some())
        };
        let fare = |s: &cubarium_voxel_flora::Stand| {
            let mut fare = crate::crave::Fare::default();
            fare.stand_fruit(fv, &phys, s, s.fruit);
            if larvae && let Some(h) = fauna.larvae.host(crate::larva::LarvaHost::Stand(s.id)) && let Some((_, t)) = crate::larva::visible(fauna, crate::larva::LarvaHost::Stand(s.id)) {
                fare.larvae(fauna, &phys, h.lineage, t);
            }
            fare
        };
        let mut cands: Vec<((f64, u64, Site), crate::crave::Fare)> = stands_within(fauna, view, fv, &a, &glider, glider.fruit_search_m, crate::maps::forage::Oracle::Fruit, |s| climbable(fv, s, &glider) && seen(s))
            .into_iter()
            .map(|c| (c, fv.stands_on(c.2).iter().find(|s| s.id == c.1).map(fare).unwrap_or_default()))
            .collect();
        by_worth(fauna, &a, &phys, need, &mut cands, |c| (c.0.0, &c.1));
        let walk: Vec<(f64, u64, Site)> = cands.iter().map(|c| c.0).collect();
        match walk_target(fauna, i, view, fv, &walk, glider.fruit_search_m, 1.0) {
            Some((go, k)) => match crave_check(fauna, i, view, fv, need, cands[k].1.tissue_per_organic()) {
                Some(check) => Some((check, crate::Steer::Check)),
                None => {
                    fauna.walking_to(a.id, walk[k].1, crate::Steer::Fruit);
                    Some((go, crate::Steer::Fruit))
                }
            },
            None => None,
        }
    };
    if let Some(go) = fruit {
        return Some(go);
    }
    check_tree(fauna, i, view, fv).map(|go| (go, crate::Steer::Check))
}

/// A vine face that is food to a glider: in fruit, or a leafy face of a vine whose larvae it
/// would see (LARVA; SP-MEAL: any leafy face, where its mouth reaches them,
/// [`glider_larva_in_reach`]; it was the vine's anchor face alone).
fn face_has_food(fauna: &(impl crate::live::AsSee + ?Sized), f: &cubarium_voxel_flora::CoveredFace) -> bool {
    let fauna = &fauna.see();
    f.fruit > 0.0 || f.leafiness > 0.0 && crate::larva::visible(fauna, crate::larva::LarvaHost::Vine(f.owner)).is_some()
}

/// RS-RIMLING: a ground-cover patch's young, walked to at the cell they sit on: a key in its own
/// namespace (apart from stand ids and vine faces' keys).
fn field_key(view: &VoxelView<'_>, site: Site) -> u64 {
    (1 << 63) | (1 << 61) | ((view.config.index(i64::from(site.x), site.y, site.z) as u64) << 3)
}

// Face food keys use a separate namespace from stand IDs and vine ledge walks.
// The flat cell address and orientation distinguish individual fruiting faces.
fn vine_fruit_key(view: &VoxelView<'_>, face: VineFace) -> u64 {
    let dir = match face.dir { FaceDir::PosX => 0, FaceDir::NegX => 1, FaceDir::PosZ => 2, FaceDir::NegZ => 3, FaceDir::Down => 4 };
    (1 << 63) | (1 << 62) | ((view.config.index(i64::from(face.x), face.y, face.z) as u64) << 3) | dir
}

/// **The covered face a vine food key names** ([`vine_fruit_key`], FAUNA-MAPS M1): the key
/// holds the face's cell and side, so the face is looked up there, not found by scanning every
/// covered face. `None` for a key that is no face key, or a face no vine covers.
fn face_by_key<'a>(view: &VoxelView<'_>, fv: &FloraView<'a>, id: u64) -> Option<&'a cubarium_voxel_flora::CoveredFace> {
    if id >> 62 != 0b11 {
        return None;
    }
    let dir = match id & 0b111 {
        0 => FaceDir::PosX,
        1 => FaceDir::NegX,
        2 => FaceDir::PosZ,
        3 => FaceDir::NegZ,
        4 => FaceDir::Down,
        _ => return None,
    };
    let cell = ((id & !(0b11 << 62)) >> 3) as usize;
    let c = view.config;
    if cell >= c.width as usize * c.depth as usize * c.height as usize {
        return None;
    }
    let (x, y, z) = c.coords(cell);
    let face = VineFace::new(x, y, z, dir);
    let cover: &'a cubarium_voxel_flora::Cover = fv.cover;
    cover.face(face).filter(|cf| vine_fruit_key(view, cf.face) == id)
}

/// The covered face holding food that food key `id` names: [`face_by_key`], and with the
/// oracle on the scan of every covered face it replaced, booked as `forage_fruit`.
fn food_face_by_key<'a>(fauna: &crate::live::See<'_>, view: &VoxelView<'_>, fv: &FloraView<'a>, id: u64) -> Option<&'a cubarium_voxel_flora::CoveredFace> {
    let got = face_by_key(view, fv, id).filter(|f| face_has_food(fauna, f));
    if crate::maps::forage::oracle_on() {
        let cover: &'a cubarium_voxel_flora::Cover = fv.cover;
        let scan = cover.iter().find(|f| face_has_food(fauna, f) && vine_fruit_key(view, f.face) == id);
        crate::maps::forage::book(crate::maps::forage::Oracle::Fruit, scan.map(|f| f.face) == got.map(|f| f.face));
    }
    got
}

fn fruit_wall_approach(fauna: &mut crate::own::Own<'_>, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, id: u64) -> Option<Actions> {
    let a = *fauna.me;
    // Both sight and remembered-face approaches must honour the walk's shun list.
    if fauna.walk_shunned(a.id, a.founder?).contains(&id) { return None; }
    let face = food_face_by_key(&crate::own::Layer::layer(&*fauna), view, fv, id)?.face;
    wall_approach(fauna, i, view, fv, face, id, crate::Steer::Fruit)
}

/// The last steps of a walk to vine `face` (walk key `id`, steered as `kind`): once within
/// its reach of the face's front, into the face, where its footprint touches the plane, with
/// feeding on. `None` farther off, shunned, or with no covered face in its body rows there.
fn wall_approach(fauna: &mut crate::own::Own<'_>, _i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, face: VineFace, id: u64, kind: crate::Steer) -> Option<Actions> {
    let a = *fauna.me;
    let founder = a.founder?;
    let phys = *fauna.config.founder(founder);
    if fauna.walk_shunned(a.id, founder).contains(&id) { return None; }
    let (x, _, z) = face.front(view)?;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), ((f64::from(x) + 0.5) * v, (f64::from(z) + 0.5) * v));
    let s = shape(&phys, a.body);
    if dx.hypot(dz) > s.r + v { return None; }
    let (low, high) = body_rows(a.pose.y_m, s, v);
    // Above or below every covered body row, this stance cannot attach. Let the
    // route find its accessible foot instead of aiming into an unreachable face.
    if !(low..=high).any(|row| row >= 0 && fv.cover.face(VineFace::new(face.x, row as u32, face.z, face.dir)).is_some()) {
        return None;
    }
    let (wx, wz) = crate::pack::centre(Site { x: face.x, y: face.y, z: face.z }, v);
    // Align with a point just outside the plane, where this body's footprint
    // touches it. A wall's voxel centre is inside solid terrain, and a ledge
    // above that centre can otherwise produce a permanent zero-length aim.
    let (nx, nz) = match face.dir {
        FaceDir::PosX => (1.0, 0.0), FaceDir::NegX => (-1.0, 0.0),
        FaceDir::PosZ => (0.0, 1.0), FaceDir::NegZ => (0.0, -1.0),
        FaceDir::Down => return None,
    };
    let offset = 0.5 * v + s.r;
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (wx + nx * offset, wz + nz * offset));
    let (dx, dz) = if dx.hypot(dz) <= PRESSED_M + EPS { (-nx, -nz) } else { (dx, dz) };
    let mut into = aim_toward(&a, dx, dz, 0.5 * v);
    into.feed = 1.0;
    fauna.walking_to(a.id, id, kind);
    Some(into)
}

/// **Fruit by sight** (S2, review §1: the seedporter's still-object recognition): the nearest
/// fruiting stand or vine wall it can climb that it sees — within its sight range for a still body at this
/// light, inside its field, the line from its eye to the crown's middle open of terrain — goes
/// into its record as its food ([`crate::perception::class::FOOD`]); with none in sight, the
/// one it last saw, for the pursuit's memory while that source still fruits. It walks to it;
/// `None` (its heuristic wanders) when it knows of none.
/// Still fruit sources selected by the fruit reflex's own sight and climb tests.
pub(crate) fn fruit_candidates(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, range: f64) -> Option<Vec<(f64, u64, Site, (f64, f64, f64))>> {
    let fauna = &fauna.see();
    fruit_offers(fauna, i, view, fv, range, false).map(|v| v.into_iter().map(|(d, id, site, at, _)| (d, id, site, at)).collect())
}

/// A still food source the fruit reflex sees: `(distance from the eye, walk key, the walk's
/// site, the point seen, what it offers there)`.
type Offer = (f64, u64, Site, (f64, f64, f64), crate::crave::Fare);

/// [`fruit_candidates`], each with what it offers this body ([`crate::crave::Fare`], SP-CRAVE):
/// a stand's hanging fruit it sees, a vine face's beads, and the larvae it sees on a host
/// (added to the same source's fruit when both are seen there). A vine face offers the beads
/// of the patch a mouth there reaches (VINE-C: one bite draws on all of them) when `patches`
/// asks for it (a craving body weighs its offers), else its own.
///
/// **FAUNA-MAPS M1**: the stands and wall faces in fruit, and the leafy faces larvae are seen
/// on, are read off the forage index's blocks within its sight (`maps::forage`) while it
/// answers for this view, else off the x strips as before; the same offers either way (each
/// source is tested live as before, and the offers are sorted by distance and unique key).
/// With the oracle on, both, booked as `forage_fruit`.
fn fruit_offers(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, range: f64, patches: bool) -> Option<Vec<Offer>> {
    let fauna = &fauna.see();
    let glider = fauna.config.founder(fauna.animals[i].founder?).glider?;
    let ix = &fauna.core().maps.forage;
    if !(fauna.config.maps.forage && ix.plants(view, fv, glider.climb_min_stand_m)) {
        return fruit_offers_from(fauna, i, view, fv, range, patches, None);
    }
    let got = fruit_offers_from(fauna, i, view, fv, range, patches, Some(ix));
    if crate::maps::forage::oracle_on() {
        let scan = fruit_offers_from(fauna, i, view, fv, range, patches, None);
        crate::maps::forage::book(crate::maps::forage::Oracle::Fruit, format!("{scan:?}") == format!("{got:?}"));
    }
    got
}

/// [`fruit_offers`] off the forage index `ix`'s blocks, or off the x strips with none.
#[allow(clippy::too_many_arguments)]
fn fruit_offers_from(fauna: &crate::live::See<'_>, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, range: f64, patches: bool, ix: Option<&crate::maps::forage::ForageIndex>) -> Option<Vec<Offer>> {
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
    let threads = fauna.core().pool_threads.max(1);
    // TICK-TAIL: a vine face's patch of beads (`patches`) is summed only for an offer whose line
    // is clear, after the clear test below, instead of for every face in sight: the patch
    // depends on the face alone and the sort and the line test read nothing of the offer's
    // fare, so the offers that come out are the same. Until then such an offer's fare is held
    // here (by its place in `seen`): where the patch is read, the face's own beads, and the
    // larvae added to it since, which are added after the beads, as they were.
    let mut held: rustc_hash::FxHashMap<usize, PatchHeld> = rustc_hash::FxHashMap::default();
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
        // TICK-TAIL-2: a face's test reads the frozen view and plants alone, so a long list of
        // faces is tested on the pool in contiguous chunks ([`pool_map`]) and the offers are
        // pushed in the order the faces were gathered, as one pass pushed them.
        let walls: Vec<&cubarium_voxel_flora::CoveredFace> = walls.filter(|f| f.fruit > 0.0 && !f.face.dir.is_underside()).collect();
        let s = shape(&phys, a.body);
        let wall_offer = |fruit: &&cubarium_voxel_flora::CoveredFace| -> Option<(f64, VineFace, Site, (f64, f64, f64), f64)> {
            let face = fruit.face;
            let (x, y, z) = face.front(view)?;
            let (sx, sz, my) = ((f64::from(x) + 0.5) * v, (f64::from(z) + 0.5) * v, (f64::from(y) + 0.5) * v);
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
            let dh = dx.hypot(dz);
            let d3 = dh.hypot(my - origin.1);
            if d3 > range || (dh > 0.0 && (dx * fx + dz * fz) / dh < cos_half) { return None; }
            let foot = flight::support_below(view, sx, sz, my)?;
            let (low, high) = body_rows(crate::surface_m(foot.y, v), s, v);
            if !(low..=high).any(|row| row >= 0 && fv.cover.face(VineFace::new(face.x, row as u32, face.z, face.dir)).is_some()) { return None; }
            Some((d3, face, foot, (sx, my, sz), fruit.fruit))
        };
        for (d3, face, foot, at, own) in pool_map(threads, &walls, wall_offer).into_iter().flatten() {
            let mut fare = Fare::default();
            if patches {
                let reach = shape(&phys, a.body).r + phys.body_at(a.body).mouth_reach_m;
                held.insert(seen.len(), PatchHeld { reach, own, larvae: Vec::new() });
            } else {
                fare.vine_fruit(fv, &phys, own);
            }
            seen.push((d3, vine_fruit_key(view, face), foot, at, fare));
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
                crate::larva::LarvaHost::Stand(id) => {
                    let Some(stand) = fv.stands_on(h.site).iter().find(|s| s.id == id && s.place != cubarium_voxel_flora::FaceLayer::Fungus) else { continue };
                    let Some((low, high)) = crate::larva::crown_band(fv, stand) else { continue };
                    // RS-RIMLING: a stand it cannot climb is food when its leaves come within its
                    // mouth's reach from the ground (a low plant).
                    let g = phys.body_at(a.body);
                    let low_enough = low - crate::surface_m(stand.site.y, v) <= g.height_m + g.mouth_reach_m;
                    if !(stand.place == cubarium_voxel_flora::FaceLayer::Plant && climbable(fv, stand, &glider)) && !low_enough {
                        continue;
                    }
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
                    if let Some(k) = seen.iter().position(|s| s.1 == id) {
                        match held.get_mut(&k) {
                            Some(p) => p.larvae.push((h.lineage, tissue)),
                            None => seen[k].4.larvae(fauna, &phys, h.lineage, tissue),
                        }
                        continue;
                    }
                    let mut fare = Fare::default();
                    fare.larvae(fauna, &phys, h.lineage, tissue);
                    seen.push((d3, id, stand.site, (sx, my, sz), fare));
                }
                crate::larva::LarvaHost::Field { .. } => {
                    // RS-RIMLING: a patch's young are seen at the cell they sit on, low on the
                    // ground, and walked to as a low plant's are.
                    let (sx, sz) = ((f64::from(h.site.x) + 0.5) * v, (f64::from(h.site.z) + 0.5) * v);
                    let my = crate::surface_m(h.site.y, v);
                    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
                    let dh = dx.hypot(dz);
                    let d3 = dh.hypot(my - origin.1);
                    if d3 > near || (dh > 0.0 && (dx * fx + dz * fz) / dh < cos_half) {
                        continue;
                    }
                    let key = field_key(view, h.site);
                    if let Some(k) = seen.iter().position(|s| s.1 == key) {
                        match held.get_mut(&k) {
                            Some(p) => p.larvae.push((h.lineage, tissue)),
                            None => seen[k].4.larvae(fauna, &phys, h.lineage, tissue),
                        }
                        continue;
                    }
                    let mut fare = Fare::default();
                    fare.larvae(fauna, &phys, h.lineage, tissue);
                    seen.push((d3, key, h.site, (sx, my, sz), fare));
                }
                crate::larva::LarvaHost::Vine(owner) => {
                    let Some(&(d3, face, foot, (sx, my, sz))) = vine_faces.get(&owner) else { continue };
                    let key = vine_fruit_key(view, face);
                    if let Some(k) = seen.iter().position(|s| s.1 == key) {
                        match held.get_mut(&k) {
                            Some(p) => p.larvae.push((h.lineage, tissue)),
                            None => seen[k].4.larvae(fauna, &phys, h.lineage, tissue),
                        }
                        continue;
                    }
                    let mut fare = Fare::default();
                    fare.larvae(fauna, &phys, h.lineage, tissue);
                    seen.push((d3, key, foot, (sx, my, sz), fare));
                }
            }
        }
    }
    // Each offer with its place in `seen` as gathered, for its held patch.
    let mut seen: Vec<(usize, Offer)> = seen.into_iter().enumerate().collect();
    seen.sort_by(|(_, p), (_, q)| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    // EDGE: of those it sees, the nearest it can walk to on its route graph.
    // TICK-TAIL-2: each line is a pure test of the frozen view, on the pool for a long list.
    let open = pool_map(threads, &seen, |(_, s)| crate::perception::line_clear(view, a.id, origin, s.3));
    let mut clear: Vec<(usize, Offer)> = seen.into_iter().zip(open).filter(|(_, open)| *open).map(|(o, _)| o).collect();
    // The held patches of the offers left: the beads, then the larvae, as gathered.
    // TICK-TAIL-2: each patch is a pure sum over the frozen plants (in its own order), on the
    // pool for a long list; the fares then take them in order, as before.
    let stocks = pool_map(threads, &clear, |(k, o)| {
        held.get(k).map(|p| flight::vine_patch(view, fv, o.3, p.reach, cubarium_voxel_flora::SpurPhase::Fruit).iter().map(|r| r.stock).sum::<f64>().max(p.own))
    });
    for ((k, o), stock) in clear.iter_mut().zip(stocks) {
        let (Some(p), Some(stock)) = (held.get(k), stock) else { continue };
        o.4.vine_fruit(fv, &phys, stock);
        for &(lineage, tissue) in &p.larvae {
            o.4.larvae(fauna, &phys, lineage, tissue);
        }
    }
    Some(clear.into_iter().map(|(_, o)| o).collect())
}

/// TICK-TAIL-2: the least items a pool job of [`pool_map`] takes: below it a list runs on the
/// calling thread (a job costs a few microseconds to hand out; one item a fraction of one).
const POOL_MAP_MIN: usize = 256;

/// **`f` of each of `items`, in order** (TICK-TAIL-2): on the compute pool in at most
/// `threads` contiguous chunks of at least [`POOL_MAP_MIN`] items when the list is that long,
/// else on this thread. `f` reads only what it borrows, so the results are those of one pass
/// whatever the thread count; the chunks come back in order ([`crate::par::run`]).
fn pool_map<T: Sync, R: Send + 'static>(threads: usize, items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    pool_chunks(threads, items.len(), |r| items[r].iter().map(&f).collect::<Vec<R>>()).into_iter().flatten().collect()
}

/// **`f` of each chunk of `0..n`, in order** ([`pool_map`]'s chunks, SLOW-DECIDERS): on the
/// compute pool in at most `threads` contiguous chunks of at least [`POOL_MAP_MIN`] when `n` is
/// that long, else `f(0..n)` on this thread. For a scan that folds its chunk into one result
/// (a nearest per key) rather than one result per item.
fn pool_chunks<R: Send + 'static>(threads: usize, n: usize, f: impl Fn(std::ops::Range<usize>) -> R + Sync) -> Vec<R> {
    let ranges = crate::par::ranges(n, threads, POOL_MAP_MIN);
    // While this thread waits on the pool it runs other bodies of the pass, whose rules may
    // come here too. One that does runs its list on this thread instead of waiting again, so
    // a body's rule nests at most one deep on a thread however many bodies the world has (a
    // second wait inside the first would nest without bound on the pool's 2 MiB stacks).
    if ranges.len() <= 1 || POOL_MAP_WAITING.get() {
        return vec![f(0..n)];
    }
    struct Waiting;
    impl Drop for Waiting {
        fn drop(&mut self) {
            POOL_MAP_WAITING.set(false);
        }
    }
    POOL_MAP_WAITING.set(true);
    let _waiting = Waiting;
    let f = &f;
    let jobs: Vec<crate::par::Job<'_, R>> = ranges.into_iter().map(|r| Box::new(move || f(r)) as crate::par::Job<'_, R>).collect();
    crate::par::run(threads, jobs)
}

thread_local! {
    /// Whether this thread is inside a [`pool_map`] wait on the pool (it changes no result: a
    /// list mapped on this thread and one mapped on the pool give the same values in order).
    static POOL_MAP_WAITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A vine fruit offer's fare held back until its line is found clear ([`fruit_offers_from`]):
/// the reach its patch of beads is read within, its own face's beads, and the larvae added to
/// it since (lineage, tissue), in order.
struct PatchHeld {
    reach: f64,
    own: f64,
    larvae: Vec<(crate::Founder, f64)>,
}

/// **The covered wall faces (not undersides) a leafy-face search reads** within `reach_m` of
/// `at` (FAUNA-MAPS M1): the forage index's leafy faces in the blocks around it (`ix`), or with
/// none every covered wall face in the x columns `col_m` puts within it, as before. Each with
/// its live record, in no particular order; the reader tests the leaves live.
fn leafy_wall_faces<'a>(
    fv: &FloraView<'a>,
    ix: Option<&crate::maps::forage::ForageIndex>,
    at: (f64, f64),
    reach_m: f64,
    col_m: impl Fn(u32) -> f64 + 'a,
) -> Box<dyn Iterator<Item = (VineFace, &'a cubarium_voxel_flora::CoveredFace)> + 'a> {
    Box::new(leafy_wall_slots(fv, ix, at, reach_m, col_m).map(|(_, face, cf)| (face, cf)))
}

/// [`leafy_wall_faces`] with each face's cover slot ([`cubarium_voxel_flora::Cover::in_slot`]).
fn leafy_wall_slots<'a>(
    fv: &FloraView<'a>,
    ix: Option<&crate::maps::forage::ForageIndex>,
    at: (f64, f64),
    reach_m: f64,
    col_m: impl Fn(u32) -> f64 + 'a,
) -> Box<dyn Iterator<Item = (usize, VineFace, &'a cubarium_voxel_flora::CoveredFace)> + 'a> {
    let cover: &'a cubarium_voxel_flora::Cover = fv.cover;
    match ix {
        Some(ix) => Box::new(ix.near(at, reach_m, crate::maps::forage::Kind::LeafyFace).into_iter().filter_map(move |k| cover.in_slot(k as usize).map(|cf| (k as usize, cf.face, cf)))),
        None => Box::new(cover.wall_faces_in_columns(move |x| col_m(x) <= reach_m).filter_map(move |face| cover.slot(face).and_then(|s| cover.in_slot(s).map(|cf| (s, face, cf))))),
    }
}

/// **SP-MEAL: the vine faces a glider sees larvae on** ([`fruit_offers`]): for each vine
/// holding larvae it would see, its leafy wall face nearest the eye at `origin` within `near`
/// metres and inside its field (`forward`, `cos_half`) that the body can reach from the ground
/// below it: `owner → (distance from the eye, face, foot, the point seen)`.
#[allow(clippy::too_many_arguments)]
fn larva_vine_faces(
    fauna: &(impl crate::live::AsSee + ?Sized),
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    a: &Animal,
    phys: &crate::FounderPhysiology,
    origin: (f64, f64, f64),
    near: f64,
    forward: (f64, f64),
    cos_half: f64,
    ix: Option<&crate::maps::forage::ForageIndex>,
) -> rustc_hash::FxHashMap<cubarium_voxel_flora::VineId, (f64, VineFace, Site, (f64, f64, f64))> {
    let fauna = &fauna.see();
    let mut best: rustc_hash::FxHashMap<cubarium_voxel_flora::VineId, (f64, VineFace, Site, (f64, f64, f64))> = rustc_hash::FxHashMap::default();
    if !fauna.larvae.hosts().any(|(k, _)| matches!(k, crate::larva::LarvaHost::Vine(_))) {
        return best;
    }
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let s = shape(phys, a.body);
    let col_m = |x: u32| ring.delta((a.pose.x, a.pose.z), ((f64::from(x) + 0.5) * v, a.pose.z)).0.abs();
    let mut seen: rustc_hash::FxHashMap<cubarium_voxel_flora::VineId, bool> = rustc_hash::FxHashMap::default();
    for (face, cf) in leafy_wall_faces(fv, ix, (a.pose.x, a.pose.z), near + v, col_m) {
        if !(cf.leafiness > 0.0) || face.dir.is_underside() {
            continue;
        }
        if !*seen.entry(cf.owner).or_insert_with(|| crate::larva::visible(fauna, crate::larva::LarvaHost::Vine(cf.owner)).is_some()) {
            continue;
        }
        let Some((x, y, z)) = face.front(view) else { continue };
        let (sx, sz, my) = ((f64::from(x) + 0.5) * v, (f64::from(z) + 0.5) * v, (f64::from(y) + 0.5) * v);
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
        let dh = dx.hypot(dz);
        let d3 = dh.hypot(my - origin.1);
        if d3 > near || (dh > 0.0 && (dx * forward.0 + dz * forward.1) / dh < cos_half) {
            continue;
        }
        if best.get(&cf.owner).is_some_and(|b| (b.0, b.1) <= (d3, face)) {
            continue;
        }
        let Some(foot) = flight::support_below(view, sx, sz, my) else { continue };
        let (low, high) = body_rows(crate::surface_m(foot.y, v), s, v);
        if !(low..=high).any(|row| row >= 0 && fv.cover.face(VineFace::new(face.x, row as u32, face.z, face.dir)).is_some()) {
            continue;
        }
        best.insert(cf.owner, (d3, face, foot, (sx, my, sz)));
    }
    best
}

/// NUTS: whether a stand's hanging fruit is seen at `d3` metres from the eye to its crown's
/// middle: within its species' `fruit_sight_m` (0: no limit, today's sight).
fn fruit_in_sight(fv: &FloraView<'_>, stand: &cubarium_voxel_flora::Stand, d3: f64) -> bool {
    let lim = fv.config.species(stand.species).fruit_sight_m;
    !(lim > 0.0) || d3 <= lim
}

/// **NUTS: the check** ([`crate::treecheck`]): a hungry grounded glider that sees no food
/// walks to the nearest host that may hold food it cannot see, within `check_search_m`, that
/// it can climb and can walk to — the one it is already walking to first, then a host it
/// remembers holding food, one it remembers empty not at all — and walking into the stem
/// climbs it to the crown, where it looks. **ECO-INT**: a latticevine with leaves is a host
/// too (for an eater that seeks larvae); its walk goes to the foot of the vine's nearest
/// leafy face it can reach from the ground, then into that face, as a walk to vine fruit
/// does, and it looks with its mouth at the face.
/// `None` with the check off or no host to check.
fn check_tree(fauna: &mut crate::own::Own<'_>, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>) -> Option<Actions> {
    use crate::larva::LarvaHost;
    use crate::treecheck::Host;
    let a = *fauna.me;
    let phys = *fauna.config.founder(a.founder?);
    // TEMPERAMENT: a loner (curious) checks trees farther off.
    let glider = crate::temperament::Dials::of(&fauna.config, &a).glider(&phys.glider?);
    let search = glider.check_search_m;
    if !(search > 0.0) {
        return None;
    }
    let (now, memory) = (fauna.tick, cubarium_voxel::ticks_at_least_one(glider.check_memory_s.max(0.0)));
    // `(distance, host, (walk key, the walk's site, the vine face a vine walk goes into))`.
    let mut near: Vec<(f64, LarvaHost, (u64, Site, Option<VineFace>))> = {
        let f = crate::own::Layer::layer(&*fauna);
        stands_within(f.core(), view, fv, &a, &glider, search, crate::maps::forage::Oracle::Check, |s| climbable(fv, s, &glider) && crate::treecheck::may_hold_hidden_food(&f, fv, &phys, Host::Stand(s)))
            .into_iter()
            .map(|(d, id, site)| (d, LarvaHost::Stand(id), (id, site, None)))
            .collect()
    };
    if crate::treecheck::seeks_larvae(fauna, &phys) {
        near.extend(vine_hosts_within(fauna, view, fv, &a, &phys, search));
        near.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    }
    // SP-PROTEIN: a walk overdue on its aim is given up (the host then reads as remembered
    // empty, so `order` drops it), and the walk's clock runs only while it walks.
    let bound = crate::treecheck::walk_bound(fauna, &a)?;
    crate::treecheck::give_up_if_overdue_own(fauna, bound);
    let aim = crate::treecheck::aim_of_own(fauna);
    let known = crate::treecheck::recall_all_own(fauna, now, memory);
    let cands = crate::treecheck::order(&near, aim, |host| known.get(&host).copied());
    let walk: Vec<(f64, u64, Site)> = cands.iter().map(|c| (c.0, c.2.0, c.2.1)).collect();
    // **The aim holds** (ECO-INT): a host it set out for that is still a candidate (in range,
    // a host, not remembered empty) and not given up by a pressed walk is the only one it
    // walks to. Where its route graph offers no way there from here (a ledge whose walkable
    // area does not join the host's, a route past the detour bound), it walks straight at it,
    // as a body off its graph does: down off the ledge, a glide from a high one. A wall in
    // the way presses, and the pressed walk gives the aim up (`teachers.press_replan_s`).
    // It was: any host it could route to this sample took the aim's place, so a body going
    // up and down ledges replaced its walk every second or two.
    let shunned = fauna.walk_shunned(a.id, a.founder?);
    let held = match cands.first() {
        Some(c) if aim == Some(c.1) && !shunned.contains(&c.2.0) => Some(0),
        _ => None,
    };
    let (go, k) = match held {
        Some(k) => match walk_to_stand(fauna, i, view, fv, &walk[..1], search, 1.0, crate::Steer::Check) {
            Some(got) => got,
            None => {
                let v = view.config.voxel_m;
                let ring = view.config.wrap_m();
                let site = walk[k].2;
                let (dx, dz) = ring.delta((a.pose.x, a.pose.z), ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v));
                fauna.walking_to(a.id, walk[k].1, crate::Steer::Check);
                (walk_toward(&a, dx, dz, 1.0), k)
            }
        },
        None => walk_to_stand(fauna, i, view, fv, &walk, search, 1.0, crate::Steer::Check)?,
    };
    crate::treecheck::aim_own(fauna, cands[k].1, bound);
    if let Some(face) = cands[k].2.2
        && let Some(into) = wall_approach(fauna, i, view, fv, face, walk[k].1, crate::Steer::Check)
    {
        return Some(into);
    }
    Some(go)
}

/// **ECO-INT: the vine hosts within `search_m`** of body `a` (horizontally, across the ring):
/// for each latticevine that may hold hidden food ([`crate::treecheck::may_hold_hidden_food`]),
/// its leafy wall face nearest the body that the body can reach from the ground below it (a
/// covered face of that column within its body rows at the foot, as for vine fruit):
/// `(distance, host, (walk key, foot, face))`, in no particular order.
///
/// **FAUNA-MAPS M1**: the leafy wall faces off the forage index's blocks within `search_m`
/// while it answers for this view, else off the x strip as before; the same hosts either way.
/// With the oracle on, both (sorted, as the check sorts them), booked as `forage_check`.
fn vine_hosts_within(
    fauna: &(impl crate::live::AsSee + ?Sized),
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    a: &Animal,
    phys: &crate::FounderPhysiology,
    search_m: f64,
) -> Vec<(f64, crate::larva::LarvaHost, (u64, Site, Option<VineFace>))> {
    let fauna = &fauna.see();
    let ix = &fauna.core().maps.forage;
    if !(fauna.config.maps.forage && phys.glider.is_some_and(|g| ix.plants(view, fv, g.climb_min_stand_m))) {
        return vine_hosts_from(fauna, view, fv, a, phys, search_m, None);
    }
    let got = vine_hosts_from(fauna, view, fv, a, phys, search_m, Some(ix));
    if crate::maps::forage::oracle_on() {
        let mut scan = vine_hosts_from(fauna, view, fv, a, phys, search_m, None);
        let mut mine = got.clone();
        let order = |p: &(f64, crate::larva::LarvaHost, (u64, Site, Option<VineFace>)), q: &(f64, crate::larva::LarvaHost, (u64, Site, Option<VineFace>))| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1));
        scan.sort_by(order);
        mine.sort_by(order);
        crate::maps::forage::book(crate::maps::forage::Oracle::Check, scan == mine);
    }
    got
}

/// [`vine_hosts_within`] off the forage index `ix`'s blocks, or off the x strip with none.
#[allow(clippy::too_many_arguments)]
fn vine_hosts_from(
    fauna: &crate::live::See<'_>,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    a: &Animal,
    phys: &crate::FounderPhysiology,
    search_m: f64,
    ix: Option<&crate::maps::forage::ForageIndex>,
) -> Vec<(f64, crate::larva::LarvaHost, (u64, Site, Option<VineFace>))> {
    let c = view.config;
    let v = c.voxel_m;
    let ring = c.wrap_m();
    let shape = shape(phys, a.body);
    let col_m = |x: u32| {
        let (dx, _) = ring.delta((a.pose.x, a.pose.z), ((f64::from(x) + 0.5) * v, a.pose.z));
        dx.abs()
    };
    // Per vine: (horizontal distance, 3-D distance, face, foot), the face least by
    // `(3-D distance, face)` of those it can reach.
    type Best = rustc_hash::FxHashMap<cubarium_voxel_flora::VineId, (f64, f64, VineFace, Site)>;
    // SLOW-DECIDERS: the faces are read on the compute pool in contiguous chunks
    // ([`pool_chunks`]), each its own nearest face per vine, the chunks' nearest then taken
    // the same way; each test reads the frozen view and plants alone, and the least by
    // `(3-D distance, face)` is the same whatever the faces' order, so the hosts are those of
    // one pass. One pass read every leafy face within the search on the body's own thread
    // (World 5: 30,000-45,000 faces, 5-10 ms for one seedporter's tree check).
    // FRUIT-BUNCH: a vine is checked at its bunches (`Cover::is_bunch`, about one face in a
    // 4 × 4 square): the walk goes to the foot of the nearest bunch's column it can reach and
    // into that face, where the vine's larvae are as on any of its faces. It was every leafy
    // face, some 16 times as many to test.
    // BUNCH-FIX: larvae are a vine's, not its bunches': a vine none of whose bunches it can
    // reach (every bunch of its blooms another vine's face, or out of reach) is checked at
    // its other leafy faces, in a second pass over those vines' faces alone.
    let (faces, rest): (Vec<(bool, VineFace, &cubarium_voxel_flora::CoveredFace)>, Vec<_>) =
        leafy_wall_slots(fv, ix, (a.pose.x, a.pose.z), search_m + v, col_m).map(|(s, face, cf)| (fv.cover.is_bunch(s), face, cf)).partition(|p| p.0);
    let scan = |faces: &[(bool, VineFace, &cubarium_voxel_flora::CoveredFace)], r: std::ops::Range<usize>| -> Best {
        let mut best = Best::default();
        for &(_, face, cf) in &faces[r] {
            if !(cf.leafiness > 0.0) {
                continue;
            }
            let Some((x, y, z)) = face.front(view) else { continue };
            let (sx, sz, my) = ((f64::from(x) + 0.5) * v, (f64::from(z) + 0.5) * v, (f64::from(y) + 0.5) * v);
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
            let dh = dx.hypot(dz);
            if dh > search_m {
                continue;
            }
            let d3 = dh.hypot(my - a.pose.y_m);
            if best.get(&cf.owner).is_some_and(|b| (b.1, b.2) <= (d3, face)) {
                continue;
            }
            let Some(foot) = flight::support_below(view, sx, sz, my) else { continue };
            let (low, high) = body_rows(crate::surface_m(foot.y, v), shape, v);
            if !(low..=high).any(|row| row >= 0 && fv.cover.face(VineFace::new(face.x, row as u32, face.z, face.dir)).is_some()) {
                continue;
            }
            best.insert(cf.owner, (dh, d3, face, foot));
        }
        best
    };
    let mut best = Best::default();
    let threads = fauna.core().pool_threads.max(1);
    let merge = |best: &mut Best, parts: Vec<Best>| {
        for part in parts {
            for (owner, b) in part {
                if best.get(&owner).is_some_and(|c| (c.1, c.2) <= (b.1, b.2)) {
                    continue;
                }
                best.insert(owner, b);
            }
        }
    };
    merge(&mut best, pool_chunks(threads, faces.len(), |r| scan(&faces, r)));
    let rest: Vec<_> = rest.into_iter().filter(|p| !best.contains_key(&p.2.owner)).collect();
    if !rest.is_empty() {
        merge(&mut best, pool_chunks(threads, rest.len(), |r| scan(&rest, r)));
    }
    best.into_iter()
        .filter_map(|(owner, (dh, _, face, foot))| {
            let vine = fv.cover.vine(owner)?;
            let cf = fv.cover.face(face)?;
            crate::treecheck::may_hold_hidden_food(fauna, fv, phys, crate::treecheck::Host::Vine(vine, cf))
                .then(|| (dh, crate::larva::LarvaHost::Vine(owner), (vine_fruit_key(view, face), foot, Some(face))))
        })
        .collect()
}

/// **SP-CRAVE: the sources in order of worth** to body `a` for `need` ([`crate::crave::worth`]),
/// most first, today's order (nearest first) among equals; with no need, today's order.
fn by_worth<T: Copy>(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, phys: &crate::FounderPhysiology, need: crate::crave::Need, offers: &mut [T], of: impl Fn(&T) -> (f64, &crate::crave::Fare)) {
    let fauna = &fauna.see();
    if need == crate::crave::Need::None {
        return;
    }
    let mut keyed: Vec<(f64, usize, T)> = offers.iter().enumerate().map(|(k, o)| {
        let (d, fare) = of(o);
        (crate::crave::worth(fauna, a, phys, need, fare, d), k, *o)
    }).collect();
    keyed.sort_by(|p, q| q.0.total_cmp(&p.0).then(p.1.cmp(&q.1)));
    for (slot, (_, _, o)) in offers.iter_mut().zip(keyed) {
        *slot = o;
    }
}

/// **SP-CRAVE: the check before plain food**: a body craving nitrogen whose walk would take it
/// to food funding less tissue per organic than a check could find
/// ([`crate::crave::hidden_tissue_per_organic`]) checks a tree instead, when one is on offer.
fn crave_check(fauna: &mut crate::own::Own<'_>, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, need: crate::crave::Need, tissue_per_organic: f64) -> Option<Actions> {
    if need != crate::crave::Need::Nitrogen {
        return None;
    }
    let phys = *fauna.config.founder(fauna.me.founder?);
    if tissue_per_organic >= crate::crave::hidden_tissue_per_organic(fauna, fv, &phys) {
        return None;
    }
    check_tree(fauna, i, view, fv)
}

fn fruit_by_sight(fauna: &mut crate::own::Own<'_>, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, day: bool) -> Option<(Actions, crate::Steer)> {
    let a = *fauna.me;
    let phys = *fauna.config.founder(a.founder?);
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let now = fauna.tick;
    let range = phys.senses.sight_range_m(day) * phys.senses.sight_still_fraction.max(0.0);
    let need = crate::crave::cravings(fauna, i).need();
    let mut clear = fruit_offers(fauna, i, view, fv, range, need != crate::crave::Need::None)?;
    by_worth(fauna, &a, &phys, need, &mut clear, |o| (o.0, &o.4));
    let cands: Vec<(f64, u64, Site)> = clear.iter().map(|s| (s.0, s.1, s.2)).collect();
    if let Some((go, k)) = walk_target(fauna, i, view, fv, &cands, range, 1.0) {
        if let Some(go) = crave_check(fauna, i, view, fv, need, clear[k].4.tissue_per_organic()) {
            return Some((go, crate::Steer::Check));
        }
        fauna.walking_to(a.id, cands[k].1, crate::Steer::Fruit);
        let (d, id, site, (sx, _, sz), _) = clear[k];
        let p = crate::own::side!(fauna, percepts).entry();
        let food = crate::perception::class::FOOD as usize;
        p.best[food] = crate::Track {
            known: true,
            id,
            class: crate::perception::class::FOOD,
            modes: crate::perception::SIGHT,
            x: sx,
            z: sz,
            y_m: crate::surface_m(site.y, v),
            site: (site.x, site.y, site.z),
            d_m: d,
            tick: now,
            ..crate::Track::default()
        };
        if let Some(into) = fruit_wall_approach(fauna, i, view, fv, id) { return Some((into, crate::Steer::Fruit)); }
        return Some((go, crate::Steer::Fruit));
    }
    // None it sees and can reach: the one it last saw, for the pursuit's memory while that
    // stand or vine face still fruits. SP-CRAVE: craving nitrogen, a check first.
    let food = crate::perception::class::FOOD as usize;
    let m = fauna.percept(a.id).map(|p| p.best[food]).unwrap_or_default();
    let memory = cubarium_voxel::ticks_at_least_one(fauna.config.perception.give_up_s);
    // FAUNA-MAPS M1: the remembered stand at the site its record holds (the walk's site this
    // reflex wrote with it: the stand's own), the face by its key; with the oracle on, the scans.
    let remembered = Site { x: m.site.0, y: m.site.1, z: m.site.2 };
    let stand_fruits = |s: &cubarium_voxel_flora::Stand, id: u64| s.id == id && (s.fruit > 0.0 || crate::larva::visible(fauna, crate::larva::LarvaHost::Stand(id)).is_some());
    let fruits = |id: u64| {
        let got = fv.stands_on(remembered).iter().any(|s| stand_fruits(s, id));
        if crate::maps::forage::oracle_on() {
            let scan = fv.stands.iter().any(|s| stand_fruits(s, id));
            crate::maps::forage::book(crate::maps::forage::Oracle::Fruit, scan == got);
        }
        got || food_face_by_key(&crate::own::Layer::layer(&*fauna), view, fv, id).is_some()
    };
    if !(m.known && now.saturating_sub(m.tick) <= memory && fruits(m.id)) {
        return None;
    }
    if let Some(go) = crave_check(fauna, i, view, fv, need, 0.0) {
        return Some((go, crate::Steer::Check));
    }
    if let Some(into) = fruit_wall_approach(fauna, i, view, fv, m.id) { return Some((into, crate::Steer::Fruit)); }
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (m.x, m.z));
    let site = Site { x: m.site.0, y: m.site.1, z: m.site.2 };
    walk_to_stand(fauna, i, view, fv, &[((dx * dx + dz * dz).sqrt(), m.id, site)], range, 1.0, crate::Steer::Fruit).map(|(go, _)| (go, crate::Steer::Fruit))
}

/// **SP-FOLLOW: the walk to its mother** ([`crate::nurse::MotherGoal::Go`]) for the glider at
/// `i`, by the fruit walk's own machinery: her centre `(x, z)`, base height `y_m`, base over
/// her support `lift_m` and support face `site`, as it senses or remembers her.
///
/// - **Off her support** (more than half a voxel up), the climbable stand whose stem or crown
///   holds her is its target, as a fruiting one is: it walks to the stem by its route graph
///   ([`walk_to_stand`]) and walking into it climbs it. Up a wall or a ledge with no stand,
///   it walks to the face under her.
/// - **On the ground** it walks to her face by its route graph, and straight at her once
///   within its reach (its radius and a voxel).
/// - **Climbing**: on her stand it climbs on; on any other (or a vine) it climbs down.
/// - **Perched**: in her crown it holds still there (feeding), as near as a crown lets it;
///   on another crown it turns to face her and then leaves it (a glide from height, else a
///   climb down); on a wall or a ledge it goes.
/// - **Gliding**, it steers toward her.
///
/// `None` when it can reach neither her stand nor her face.
///
/// LS-NURSE: a body of a lineage that does not climb (no glider table, the loftstrider calf)
/// takes the ground walk alone, her face as its target.
#[allow(clippy::too_many_arguments)]
pub(super) fn to_mother<L: crate::own::Rules + ?Sized>(
    fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>,
    x: f64, z: f64, y_m: f64, lift_m: f64, site: (u32, u32, u32),
) -> Option<Actions> {
    let a = fauna.animal(i);
    let phys = *fauna.layer().core().config.founder(a.founder?);
    let glider = phys.glider;
    let c = view.config;
    let v = c.voxel_m;
    let ring = c.wrap_m();
    let s = shape(&phys, a.body);
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
    let dg = dx.hypot(dz);
    // The stand she is up: a climbable one whose stem or crown holds her at her height.
    let her_stand: Option<(f64, u64, Site)> = if let Some(glider) = glider.filter(|_| lift_m > 0.5 * v) {
        let mut best: Option<(f64, u64, Site)> = None;
        let mut consider = |st: &cubarium_voxel_flora::Stand| {
            if !climbable(fv, st, &glider) {
                return;
            }
            let Some((low, high)) = crown_span(fv, st.site) else { return };
            let (sx, sz) = ((f64::from(st.site.x) + 0.5) * v, (f64::from(st.site.z) + 0.5) * v);
            let (ex, ez) = ring.delta((sx, sz), (x, z));
            let reach = (s.r + 0.5 * v).max(low.radius_m).max(high.radius_m) + v;
            // From its foot (she may hang on the stem, eating) to its crown top.
            let (bottom, top) = (crate::surface_m(st.site.y, v) - EPS, (high.cell + 1) as f64 * v + EPS);
            let d = ex.hypot(ez);
            if d <= reach && (bottom..=top).contains(&y_m) && best.is_none_or(|(b, id, _)| d < b || (d == b && st.id < id)) {
                best = Some((d, st.id, st.site));
            }
        };
        let col = ((x / v).floor() as i64).rem_euclid(i64::from(c.width));
        let row = if c.topology.wraps_z() { c.wrap().z((z / v).floor() as i64).unwrap() } else { (z / v).floor().clamp(0.0, f64::from(c.depth.saturating_sub(1))) as u32 };
        match fv.stands_near(col, row, c.width, c.depth) {
            Some(near) => near.for_each(|k| consider(&fv.stands[k as usize])),
            None => fv.stands.iter().for_each(&mut consider),
        }
        best
    } else {
        None
    };
    let on_hers = |anchor: Option<PerchAnchor>| match anchor {
        Some(PerchAnchor::Stand { site: st, .. }) => her_stand.is_some_and(|h| h.2 == st),
        _ => false,
    };
    let toward = walk_toward(&a, dx, dz, 0.0);
    let search = dg.max(phys.senses.sight_m);
    match a.mobility.mode {
        MobilityMode::Ground => {
            if let Some((_, id, st)) = her_stand {
                let (sx, sz) = ((f64::from(st.x) + 0.5) * v, (f64::from(st.z) + 0.5) * v);
                let (ex, ez) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
                return walk_to_stand(fauna, i, view, fv, &[(ex.hypot(ez), id, st)], search, 0.0, crate::Steer::Nurse).map(|(go, _)| go);
            }
            if dg <= s.r + v {
                return Some(toward);
            }
            let face = Site { x: site.0, y: site.1, z: site.2 };
            let (go, _) = walk_target(fauna, i, view, fv, &[(dg, FaunaCore::walk_key_face(face), face)], search, 0.0)?;
            fauna.walking_to(a.id, FaunaCore::walk_key_face(face), crate::Steer::Nurse);
            Some(go)
        }
        MobilityMode::Climb => {
            if !on_hers(a.mobility.perch.map(|p| p.anchor)) {
                fauna.me_mut(i).mobility.falling = true;
            }
            Some(Actions { forward: 1.0, turn: 0.0, feed: 0.0 })
        }
        MobilityMode::Perched => match a.mobility.perch.map(|p| p.anchor) {
            anchor @ Some(PerchAnchor::Stand { .. }) => {
                if on_hers(anchor) {
                    return Some(Actions { forward: 0.0, turn: 0.0, feed: 1.0 });
                }
                // Facing her within about 15° (the turn is twice the angle), it goes.
                let aligned = toward.turn.abs() < 0.5;
                Some(Actions { forward: if aligned { 1.0 } else { 0.0 }, turn: toward.turn, feed: 0.0 })
            }
            _ => Some(Actions { forward: 1.0, turn: toward.turn, feed: 0.0 }),
        },
        MobilityMode::Glide => Some(Actions { forward: 1.0, turn: toward.turn, feed: 0.0 }),
        _ => None,
    }
}

/// **The arboreal refuge** (S2, [`crate::vigil`]): a grounded glider walks to the nearest stand
/// it can climb within `search_m` (walking into the stem climbs it); `None` with none.
pub(super) fn refuge_step<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, search_m: f64) -> Option<Actions> {
    let a = fauna.animal(i);
    let glider = fauna.layer().core().config.founder(a.founder?).glider?;
    if a.mobility.mode == MobilityMode::Perched {
        // Leave an unsafe bush for a reachable high crown or mesa.
        return roost_target(fauna, i, view, fv, search_m, false, |_| true).and_then(|r| go_roost(fauna, i, view, fv, r));
    }
    if a.mobility.mode != MobilityMode::Ground {
        return None;
    }
    let safe = refuge_height_m(&fauna.layer().config);
    let cands = stands_within(fauna.layer().core(), view, fv, &a, &glider, search_m, crate::maps::forage::Oracle::Roost, |s| {
        climbable(fv, s, &glider) && safe_crown(fv, s.site, view.config.voxel_m, safe)
    });
    walk_to_stand(fauna, i, view, fv, &cands, search_m, 0.0, crate::Steer::Flee).map(|(go, _)| go)
        .or_else(|| roost_target(fauna, i, view, fv, search_m, false, |_| true).and_then(|r| go_roost(fauna, i, view, fv, r)))
}

/// The stands `keep` accepts within `search_m` of body `a` (straight, across the ring),
/// nearest first: `(distance, id, site)`. `keep` accepts only stands [`climbable`] for
/// `glider` (every caller's does).
///
/// **FAUNA-MAPS M1**: read off the forage index's climbable stands in the blocks within
/// `search_m` (`maps::forage`) while it answers for this view, else the x strip as before; the
/// same stands either way, sorted alike. With the oracle on, both, booked as `check`.
#[allow(clippy::too_many_arguments)]
fn stands_within(
    core: &FaunaCore,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    a: &Animal,
    glider: &Glider,
    search_m: f64,
    check: crate::maps::forage::Oracle,
    keep: impl Fn(&cubarium_voxel_flora::Stand) -> bool,
) -> Vec<(f64, u64, Site)> {
    let ix = &core.maps.forage;
    if !(core.config.maps.forage && ix.plants(view, fv, glider.climb_min_stand_m)) {
        return stands_within_of(view, a, search_m, &keep, stands_in_columns(fv, view, a.pose.x, search_m));
    }
    let near = ix.near((a.pose.x, a.pose.z), search_m, crate::maps::forage::Kind::Climb);
    let got = stands_within_of(view, a, search_m, &keep, near.into_iter().filter_map(|k| fv.stands.get(k as usize)));
    if crate::maps::forage::oracle_on() {
        let scan = stands_within_of(view, a, search_m, &keep, stands_in_columns(fv, view, a.pose.x, search_m));
        crate::maps::forage::book(check, scan == got);
    }
    got
}

/// [`stands_within`] over the candidate `stands`.
fn stands_within_of<'s>(
    view: &VoxelView<'_>,
    a: &Animal,
    search_m: f64,
    keep: &dyn Fn(&cubarium_voxel_flora::Stand) -> bool,
    stands: impl Iterator<Item = &'s cubarium_voxel_flora::Stand>,
) -> Vec<(f64, u64, Site)> {
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    // REFLEX-FIX: only the columns within `search_m`; sorted by distance and id below.
    let mut out: Vec<(f64, u64, Site)> = stands
        .filter(|s| keep(s))
        .filter_map(|s| {
            let sx = (f64::from(s.site.x) + 0.5) * v;
            let sz = (f64::from(s.site.z) + 0.5) * v;
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
            let d = (dx * dx + dz * dz).sqrt();
            (d <= search_m).then_some((d, s.id, s.site))
        })
        .collect();
    out.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    out
}

/// **The stands rooted in the columns within `reach_m` of `x_m`** across the ring (each
/// column's centre within it; REFLEX-FIX): the view's stands are sorted by site, so by
/// column, and each column's run is found by bisection. Every stand whose column centre
/// lies within `reach_m` is among them (a margin of a column each way); column by column,
/// in stand order within each.
fn stands_in_columns<'a>(
    fv: &FloraView<'a>,
    view: &VoxelView<'_>,
    x_m: f64,
    reach_m: f64,
) -> impl Iterator<Item = &'a cubarium_voxel_flora::Stand> + 'a {
    let stands: &'a [cubarium_voxel_flora::Stand] = fv.stands;
    let width = i64::from(view.config.width);
    let v = view.config.voxel_m;
    let (lo, hi) = if reach_m.is_finite() && x_m.is_finite() && v > 0.0 && width > 0 {
        (((x_m - reach_m) / v - 0.5).floor() as i64 - 1, ((x_m + reach_m) / v - 0.5).ceil() as i64 + 1)
    } else {
        (0, width - 1)
    };
    let columns: Vec<u32> = if hi - lo + 1 >= width {
        (0..width as u32).collect()
    } else {
        (lo..=hi).map(|c| c.rem_euclid(width) as u32).collect()
    };
    columns.into_iter().flat_map(move |c| {
        let start = stands.partition_point(|s| s.site.x < c);
        let end = start + stands[start..].partition_point(|s| s.site.x <= c);
        stands[start..end].iter()
    })
}

/// The nodes ahead on a route a walk's waypoint looks along: a cost bound, not a knob.
pub(crate) const ROUTE_LOOKAHEAD: usize = 12;

/// The headings a body off its route graph tries for a glide off its ledge
/// ([`off_graph_exit`]): a resolution, not a knob.
const GLIDE_HEADINGS: u32 = 16;

/// **EDGE-2: the way off a face off the route graph**, for a grounded body standing where its
/// lineage's route graph has no node within its own reach that its motor walks to, or only
/// nodes on islands ([`crate::RouteGraph::node_under`]; SP-STUCK):
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum OffGraph {
    /// It is on its graph.
    On,
    /// The first face of its own body's walking way back onto it ([`crate::RouteGraph::way_on`],
    /// out to `teachers.way_on_m`).
    Way(Site),
    /// With no walking way, a glider's heading off its ledge: walking that way, the edge
    /// starts a glide ([`glide_off_edge`]); of those, the nearest to the direction it wants.
    Glide(f64),
    /// Neither: it is cornered, and holds still.
    Cornered,
}

/// [`OffGraph`] for body `a`, wanting to go along `(want_x, want_z)` (any length; zero for
/// no preference).
pub(crate) fn off_graph_exit(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, fv: &FloraView<'_>, a: &Animal, want: (f64, f64)) -> OffGraph {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::RouteExit);
    let Some(founder) = a.founder else { return OffGraph::On };
    let graph = fauna.routes(view, founder);
    off_graph_exit_on(fauna, &graph, view, fv, a, want)
}

/// [`off_graph_exit`] for the deciding body's write side ([`crate::own`]).
pub(crate) fn off_graph_exit_own(fauna: &mut crate::own::Own<'_>, view: &VoxelView<'_>, fv: &FloraView<'_>, a: &Animal, want: (f64, f64)) -> OffGraph {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::RouteExit);
    let Some(founder) = a.founder else { return OffGraph::On };
    let graph = fauna.routes(view, founder);
    off_graph_exit_on(fauna, &graph, view, fv, a, want)
}

/// [`off_graph_exit`] on lineage graph `graph`, read only.
fn off_graph_exit_on(fauna: &(impl crate::live::AsSee + ?Sized), graph: &crate::RouteGraph, view: &VoxelView<'_>, fv: &FloraView<'_>, a: &Animal, want: (f64, f64)) -> OffGraph {
    let fauna = &fauna.see();
    let Some(founder) = a.founder else { return OffGraph::On };
    let open = crate::passage_view(view, founder.passes_doors());
    let view = &open;
    let tc = fauna.config.teachers;
    let phys = *fauna.config.founder(founder);
    let v = view.config.voxel_m;
    let body = phys.body_at(a.body);
    let r = body.footprint_radius();
    let own = (r / v).ceil().max(0.0) as u32;
    let (headroom, step, wade) = (body.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(&body));
    let xz = (a.pose.x, a.pose.z);
    if graph.node_under(view, a.site, xz, r, headroom, step, wade, own).is_some() {
        return OffGraph::On;
    }
    let cols = if tc.way_on_m.is_finite() && tc.way_on_m > 0.0 { (tc.way_on_m / v).ceil() as u32 } else { 0 };
    if let Some(f) = graph.way_on(view, a.site, xz, r, headroom, step, wade, own, cols) {
        return OffGraph::Way(f);
    }
    if let Some(glider) = phys.glider {
        let s = shape(&phys, a.body);
        let want_h = if want.0 * want.0 + want.1 * want.1 > 0.0 { Some(want.0.atan2(want.1)) } else { None };
        let mut best: Option<(f64, f64)> = None;
        for k in 0..GLIDE_HEADINGS {
            let h = f64::from(k) * std::f64::consts::TAU / f64::from(GLIDE_HEADINGS);
            let mut b = *a;
            b.pose.heading_rad = h;
            if glide_off_edge(view, fv, &b, s, &glider, &phys).is_none() {
                continue;
            }
            let off = want_h.map_or(0.0, |w| {
                let d = (h - w).rem_euclid(std::f64::consts::TAU);
                d.min(std::f64::consts::TAU - d)
            });
            if best.is_none_or(|(o, _)| off < o) {
                best = Some((off, h));
            }
        }
        if let Some((_, h)) = best {
            return OffGraph::Glide(h);
        }
    }
    OffGraph::Cornered
}

/// **EDGE: a reflex's walk to a stand** (the refuge, the roost, the fruit search): of
/// `cands` (`(distance, id, site)`, nearest first), the first the body can walk to on its
/// lineage's route graph — a node within its stem reach (its radius and half a voxel) of the
/// stem, on the stand's layer or one either side, routed from the body's node in at most
/// `teachers.route_detour × search_m` — and the actions that walk it there: straight at the
/// stem when the line is walkable, else toward the farthest of the next route nodes it can
/// walk straight to. A body off its graph walks straight, as before.
///
/// **A pressed walk re-plans**: a target walked to for `teachers.press_replan_s` while the
/// body has pressed that long without a break (held forward, its motor delivering under
/// `teachers.motor_refused`) is given up for `teachers.press_shun_s`, and the next is taken. Returns the actions and the index in
/// `cands`; `None` when it can reach none of them.
#[allow(clippy::too_many_arguments)]
fn walk_to_stand<L: crate::own::Rules + ?Sized>(
    fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>,
    cands: &[(f64, u64, Site)], search_m: f64, feed: f64, kind: crate::Steer,
) -> Option<(Actions, usize)> {
    let (go, k) = walk_target(fauna, i, view, fv, cands, search_m, feed)?;
    fauna.walking_to(fauna.animal(i).id, cands[k].1, kind);
    Some((go, k))
}

pub(crate) fn walk_target<L: crate::own::Rules + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    _fv: &FloraView<'_>,
    cands: &[(f64, u64, Site)],
    search_m: f64,
    feed: f64,
) -> Option<(Actions, usize)> {
    #[cfg(feature = "profile")]
    let _act_part = crate::act_profile::nested(crate::act_profile::Stage::RouteWalk);
    let a = fauna.animal(i);
    let founder = a.founder?;
    let open = crate::passage_view(view, founder.passes_doors());
    let view = &open;
    let phys = *fauna.layer().core().config.founder(founder);
    let tc = fauna.layer().config.teachers;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let shunned = fauna.walk_shunned(a.id, founder);
    if cands.is_empty() {
        return None;
    }
    let graph = fauna.routes(view, founder);
    let body = phys.body_at(a.body);
    let r = body.footprint_radius();
    let own = (r / v).ceil().max(0.0) as u32;
    let from = graph.node_under(view, a.site, (a.pose.x, a.pose.z), r, body.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(&body), own);
    // EDGE-2: off its graph (SP-STUCK: or on an island of it, or by a node its motor does not
    // reach), it does not walk straight at a stem over a drop or into a wall: it takes its own
    // way back on, else glides off its ledge, else it can reach none.
    if from.is_none() {
        let &(_, id, site) = cands.iter().find(|c| !shunned.contains(&c.1))?;
        let stem = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
        let (sx, sz) = ring.delta((a.pose.x, a.pose.z), (stem.0, stem.1));
        let exit_graph = fauna.routes(view, founder);
        let (dx, dz) = match off_graph_exit_on(&fauna.layer(), &exit_graph, view, _fv, &a, (sx, sz)) {
            OffGraph::On => (sx, sz),
            OffGraph::Way(f) => ring.delta((a.pose.x, a.pose.z), ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v)),
            OffGraph::Glide(h) => (h.sin(), h.cos()),
            OffGraph::Cornered => return None,
        };
        let k = cands.iter().position(|c| c.1 == id).expect("a candidate");
        return Some((walk_toward(&a, dx, dz, feed), k));
    }
    let reach = ((r + 0.5 * v) / v).floor().max(1.0) as u32;
    let steps = tc.route_detour.max(0.0) * search_m / v;
    let max_steps = if steps.is_finite() { steps.ceil().min(f64::from(u32::MAX)) as u32 } else { u32::MAX };
    for (k, &(_, id, site)) in cands.iter().enumerate() {
        if shunned.contains(&id) {
            continue;
        }
        let stem = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
        let aim = match from {
            None => unreachable!("handled above"),
            Some(from) => {
                let Some(goal) = graph.node_near_where(site, stem, reach, |f| f.y.abs_diff(site.y) <= 1) else {
                    continue;
                };
                if graph.components[goal] != graph.components[from] {
                    continue;
                }
                if goal == from || graph.walk_line_to(from, (a.pose.x, a.pose.z), stem, goal) {
                    Some(stem)
                } else {
                    graph.path(from, goal, max_steps).and_then(|p| graph.waypoint(&p, (a.pose.x, a.pose.z), ROUTE_LOOKAHEAD))
                }
            }
        };
        let Some((tx, tz)) = aim else { continue };
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (tx, tz));
        return Some((walk_toward(&a, dx, dz, feed), k));
    }
    None
}

impl crate::Fauna {
    /// [`crate::Command::IntroduceAloft`] for a glider (F3). The command sees the world
    /// and not the plant layer, so a pose in the air is introduced **gliding, its perch
    /// unresolved** ([`Mobility::falling`] set in `Glide`): its first tick perches it on
    /// the crown top of a climbable stand its base meets at its centre column, or else it
    /// glides on. A base on the floor below walks; a base in the air under
    /// `glide_min_height_m` over the floor is refused, as is a body inside solid.
    pub(crate) fn introduce_glider_aloft(
        &mut self,
        world: &World,
        pose: crate::Pose,
        founder: Founder,
        stores: crate::StartingStores,
    ) -> bool {
        let phys = *self.config.founder(founder);
        let Some(glider) = phys.glider else {
            return false;
        };
        let Some((body, reserve)) = stores.resolve(&phys.core) else {
            return false;
        };
        if !pose.is_finite() || !pose.y_m.is_finite() {
            return false;
        }
        let view = world.view();
        let s = shape(&phys, body);
        if flight::blocked(&view, s, pose.x, pose.z, pose.y_m) {
            return false;
        }
        let Some((floor_top, site)) = floor_at(&view, pose.x, pose.z, pose.y_m) else {
            return false;
        };
        let on_floor = (pose.y_m - floor_top).abs() <= EPS;
        if !on_floor && pose.y_m - floor_top < glider.glide_min_height_m - EPS {
            return false;
        }
        if !self.introduce_body(
            world,
            site,
            crate::Species::Frondgrazer,
            Some(founder),
            body,
            Some(reserve),
            pose.heading_rad,
        ) {
            return false;
        }
        let id = self.ledger.births - 1;
        // ECS-S8a: an introduction runs between ticks, in a lane.
        self.lane(|cx| {
            let i = cx.animals.binary_search_by_key(&id, |a| a.id).expect("just placed");
            let a = &mut cx.animals[i];
            if on_floor {
                a.pose = crate::Pose { y_m: floor_top, ..pose };
                set_mode(a, MobilityMode::Ground, None, false);
            } else {
                a.pose = pose;
                set_mode(a, MobilityMode::Glide, None, true);
            }
        });
        true
    }
}

#[cfg(test)]
#[path = "seedporter_index_tests.rs"]
mod seedporter_index_tests;

#[cfg(test)]
#[path = "bunch_hosts_tests.rs"]
mod bunch_hosts_tests;

#[cfg(test)]
#[path = "bunch_handful_tests.rs"]
mod bunch_handful_tests;

#[cfg(test)]
#[path = "tick_tail_fruit_indep_tests.rs"]
mod tick_tail_fruit_indep_tests;

#[cfg(test)]
mod maps_independent_tests;

#[cfg(test)]
mod pool_map_tests {
    use super::{POOL_MAP_MIN, pool_chunks, pool_map};

    /// TICK-TAIL-2: `pool_map` gives what one pass in order gives, at any thread count, for a
    /// list below one job's least, of exactly a few jobs' worth, and of an uneven length.
    #[test]
    fn pool_map_is_the_serial_map_in_order_at_any_thread_count() {
        for n in [0, 1, POOL_MAP_MIN - 1, 4 * POOL_MAP_MIN, 7 * POOL_MAP_MIN + 13] {
            let items: Vec<u64> = (0..n as u64).map(|k| k.wrapping_mul(0x9E37_79B9_7F4A_7C15)).collect();
            let serial: Vec<u64> = items.iter().map(|x| x.rotate_left(7) ^ 3).collect();
            for threads in [1, 2, 3, 8] {
                assert_eq!(pool_map(threads, &items, |x| x.rotate_left(7) ^ 3), serial, "{n} items at {threads} threads");
            }
        }
    }

    /// SLOW-DECIDERS: `pool_chunks` cuts `0..n` into contiguous chunks that come back in order
    /// and cover it once, so a fold over each chunk merged by an order-free rule (the vine
    /// scan's nearest face per vine: the least by distance then face) is the one pass's.
    #[test]
    fn pool_chunks_cover_the_range_in_order_and_a_least_per_key_is_the_serial_one() {
        for n in [0, 1, POOL_MAP_MIN - 1, 4 * POOL_MAP_MIN, 7 * POOL_MAP_MIN + 13] {
            // (key, distance, face): few keys, distances with ties, faces unique.
            let items: Vec<(u64, u64, u64)> = (0..n as u64).map(|k| (k.wrapping_mul(0x9E37_79B9_7F4A_7C15) % 17, (k * 7919) % 23, k)).collect();
            let least = |part: &[(u64, u64, u64)]| {
                let mut m = std::collections::BTreeMap::<u64, (u64, u64)>::new();
                for &(key, d, face) in part {
                    if m.get(&key).is_some_and(|&b| b <= (d, face)) {
                        continue;
                    }
                    m.insert(key, (d, face));
                }
                m
            };
            let serial = least(&items);
            for threads in [1, 2, 3, 8] {
                let parts = pool_chunks(threads, n, |r| r);
                let flat: Vec<usize> = parts.iter().flat_map(|r| r.clone()).collect();
                assert_eq!(flat, (0..n).collect::<Vec<_>>(), "{n} at {threads} threads: the chunks in order, once each");
                let mut merged = std::collections::BTreeMap::<u64, (u64, u64)>::new();
                for part in pool_chunks(threads, n, |r| least(&items[r])) {
                    for (key, b) in part {
                        if merged.get(&key).is_some_and(|&c| c <= b) {
                            continue;
                        }
                        merged.insert(key, b);
                    }
                }
                assert_eq!(merged, serial, "{n} items at {threads} threads");
            }
        }
    }
}

#[cfg(test)]
#[path = "tick_tail_2_nest_indep_tests.rs"]
mod tick_tail_2_nest_indep_tests;

#[cfg(test)]
#[path = "tick_tail_2_fruit_indep_tests.rs"]
mod tick_tail_2_fruit_indep_tests;

//! Colony event and territory adapters (COLONY-FX, RENDER-FX-PLAN slice P3): a deterred bite's
//! puff at the biter's mouth, a bud's swarm from the mother's nest to the daughter's, and a
//! worker trail per hunted host, nest → down the home trunk → across the ground → up the host to
//! its crown, its specks ∝ the workers × the host's share of the colony's kills.
//!
//! The defaults in [`ColonyFx`] are Wrysk's picks of 2026-10-25 from the §5 Q1–Q3 candidates
//! (art/gen/runs/colony-fx-2026-10-21/mp4/): trails C (amber sparks), puff A (cyan shimmer) and
//! swarm C (amber knot), the swarm "to match the color of the worker trails".
use std::collections::HashMap;
use std::sync::Arc;

use super::{Effects, Identity};
use cubarium_gpu::particles::{Class, Emitter, EmitterId, Kind, Schedule};
use cubarium_gpu::wgpu_backend::render_core::particles::colony as look;
use cubarium_voxel::{TICK_HZ, VoxelView};
use cubarium_voxel_fauna::{
    Animal, FaunaView,
    colony::{self, ColonyEvent},
    larva::LarvaHost,
};
use cubarium_voxel_flora::{FloraView, Site, Stand};
use serde::{Deserialize, Serialize};

/// The colony kinds' presenter values (`[particles.colony]`). Presentation only. The tones pick
/// rows of the renderer's look tables (`render_core::particles::colony`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColonyFx {
    /// A row of `TRAIL_LOOKS`: the specks' colour and straying.
    pub trail_tone: u8,
    /// A trail speck's diameter, voxels.
    pub trail_size_vox: f32,
    /// Specks on a host's trail per worker of the colony, times the host's share of its kills.
    pub trail_specks_per_worker: f32,
    /// At most this many specks on one trail.
    pub trail_specks_max: u16,
    /// A speck's pace along its trail, voxels a second.
    pub trail_speed_vox_s: f32,
    /// Whether the specks show crossing the ground between trees (false: bark and vine only,
    /// faded out over the ground stretch).
    pub trail_ground: bool,
    /// The trail's spiral round a trunk: voxels beyond the trunk's radius (its widest trunk
    /// layer's), so the specks run on the bark rather than inside the wood.
    pub trail_bark_vox: f32,
    /// The trail's spiral round a trunk: voxels of height a turn.
    pub trail_turn_vox: f32,
    /// How far the specks ride above the ground, voxels: at least the core's soft depth
    /// (`soft_vox`), or the front-depth fade hides a speck lying on its surface.
    pub trail_lift_vox: f32,
    /// A row of `PUFF_LOOKS`.
    pub puff_tone: u8,
    pub puff_size_vox: f32,
    pub puff_count: u16,
    /// Sim seconds a puff lasts.
    pub puff_life_s: f32,
    /// Whether a puff follows the biter's mouth (true) or hangs where the bite was.
    pub puff_follow: bool,
    /// A row of `SWARM_LOOKS`.
    pub swarm_tone: u8,
    pub swarm_size_vox: f32,
    pub swarm_count: u16,
    /// The cloud's mean pace from the mother's nest to the daughter's, voxels a second.
    pub swarm_speed_vox_s: f32,
}

impl Default for ColonyFx {
    fn default() -> Self {
        Self {
            trail_tone: 2,
            trail_size_vox: 0.25,
            trail_specks_per_worker: 0.5,
            trail_specks_max: 256,
            trail_speed_vox_s: 3.0,
            trail_ground: true,
            trail_bark_vox: 1.0,
            trail_turn_vox: 24.0,
            trail_lift_vox: 0.5,
            puff_tone: 0,
            puff_size_vox: 0.35,
            puff_count: 24,
            puff_life_s: 1.2,
            puff_follow: false,
            swarm_tone: 2,
            swarm_size_vox: 0.25,
            swarm_count: 32,
            swarm_speed_vox_s: 6.0,
        }
    }
}

fn seconds(tick: u64) -> f64 {
    tick as f64 / f64::from(TICK_HZ)
}
fn seed(tick: u64, a: u64, b: u64, tone: u8) -> u32 {
    let mut x = tick ^ a.rotate_left(21) ^ b.rotate_left(43) ^ u64::from(tone);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    (x ^ (x >> 31)) as u32
}
fn site(s: Site) -> [f32; 3] {
    [s.x as f32 + 0.5, s.y as f32 + 1.0, s.z as f32 + 0.5]
}
fn host(host: LarvaHost, fauna: FaunaView<'_>, flora: FloraView<'_>) -> Option<[f32; 3]> {
    fauna
        .larvae
        .host(host)
        .map(|h| site(h.site))
        .or_else(|| match host {
            LarvaHost::Stand(id) => flora
                .stands
                .iter()
                .find(|s| s.id == id)
                .map(|s| site(s.site)),
            LarvaHost::Vine(id) => flora.cover.vine(id).map(|v| site(v.root)),
            // RS-RIMLING: a ground-cover patch, at its corner cell.
            LarvaHost::Field { anchor, .. } => Some(site(anchor)),
        })
}
/// A host's crown, voxels of height: the lowest and highest of its foliage-bearing layers' bands
/// (`larva::crown_band`'s rule); `None` for a vine or a crownless stand.
fn crown(stand: Option<&Stand>, flora: FloraView<'_>, voxel_m: f64) -> Option<(f32, f32)> {
    let s = stand?;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for l in flora.layers(s) {
        if l.stock > 0.0 {
            lo = lo.min(l.band_m[0]);
            hi = hi.max(l.band_m[1]);
        }
    }
    (lo.is_finite() && hi.is_finite()).then(|| ((lo / voxel_m) as f32, (hi / voxel_m) as f32))
}
/// Where a nest on `h` stands when its body is gone (`colony::anchor_pose`'s rule): a stand's
/// column at mid-crown, a vine's root face.
fn nest_of(h: LarvaHost, fauna: FaunaView<'_>, flora: FloraView<'_>, voxel_m: f64) -> Option<[f32; 3]> {
    let mut p = host(h, fauna, flora)?;
    let stand = stand_at_host(h, fauna.larvae.host(h).map(|host| host.site), flora);
    if let Some((lo, hi)) = crown(stand, flora, voxel_m) {
        p[1] = 0.5 * (lo + hi);
    }
    Some(p)
}
/// A body's place, world voxels on the canonical lap.
fn at_pose(a: &Animal, voxel_m: f64, width: f32) -> [f32; 3] {
    [
        ((a.pose.x / voxel_m) as f32).rem_euclid(width),
        (a.pose.y_m / voxel_m) as f32,
        (a.pose.z / voxel_m) as f32,
    ]
}
/// An animal's mouth, world voxels on the canonical lap: ahead of its centre by its footprint and
/// its reach, at the middle of its mouth band. A body with no founder gives its centre.
pub(super) fn mouth(fauna: FaunaView<'_>, a: &Animal, voxel_m: f64, width: f32) -> [f32; 3] {
    let (fx, fz) = a.pose.forward();
    let (ahead, up) = cubarium_voxel_fauna::body_of(fauna.config, a).map_or((0.0, 0.0), |b| {
        (b.footprint_radius() + b.mouth_reach_m, 0.5 * (b.mouth_floor_m + b.mouth_ceiling_m))
    });
    [
        (((a.pose.x + ahead * fx) / voxel_m) as f32).rem_euclid(width),
        ((a.pose.y_m + up) / voxel_m) as f32,
        ((a.pose.z + ahead * fz) / voxel_m) as f32,
    ]
}
/// Relative displacement on the shortest continuous lap; the anchor stays canonical.
pub(super) fn relative(anchor: [f32; 3], to: [f32; 3], width: f32) -> [f32; 3] {
    let mut delta = std::array::from_fn(|i| to[i] - anchor[i]);
    if width > 0.0 {
        delta[0] = (delta[0] + width * 0.5).rem_euclid(width) - width * 0.5;
    }
    delta
}
fn norm(a: [f32; 3]) -> f32 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// A following puff's mouth at the last two ticks it was seen, so the frame clock moves it
/// between them (one tick behind, as the figures move) rather than in tick steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Track {
    pub biter: u64,
    pub width: f32,
    pub prev: [f32; 3],
    pub cur: [f32; 3],
    pub t_cur: f64,
}
impl Track {
    /// The anchor at sim time `now`: from `prev` at the last observation to `cur` one tick later.
    pub fn at(&self, now: f64) -> [f32; 3] {
        let u = (((now - self.t_cur) * f64::from(TICK_HZ)) as f32).clamp(0.0, 1.0);
        let d = relative(self.prev, self.cur, self.width);
        let mut p = [self.prev[0] + d[0] * u, self.prev[1] + d[1] * u, self.prev[2] + d[2] * u];
        if self.width > 0.0 {
            p[0] = p[0].rem_euclid(self.width);
        }
        p
    }
    fn saw(&mut self, mouth: [f32; 3], t: f64) {
        if t > self.t_cur {
            self.prev = self.at(t);
            self.cur = mouth;
            self.t_cur = t;
        }
    }
}

/// A trail's route, relative to its anchor (the nest) and continuous across `x = W`, and its
/// ground stretch in voxels of arc length.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Route {
    pub points: Arc<[[f32; 3]]>,
    pub ground: (f32, f32),
    length: f32,
    radius: f32,
}

impl Route {
    fn from_points(points: &[[f32; 3]], nest: [f32; 3], ground: (f32, f32)) -> Self {
        let points: Arc<[[f32; 3]]> = points.iter()
            .map(|p| [p[0] - nest[0], p[1] - nest[1], p[2] - nest[2]]).collect();
        let length = len(&points);
        let radius = points.iter().map(|p| norm(*p)).fold(0.0, f32::max);
        Self { points, ground, length, radius }
    }
}

/// Where a route's ends stand, quantized: it is rebuilt only when one moves.
type RouteKey = [i32; 8];
#[derive(Clone, Default)]
pub(super) struct Routes(HashMap<(u64, LarvaHost), (RouteKey, Route)>);

/// One end of a trail on a tree: its column's centre `(x, z)` (world voxels, unwrapped), where
/// it meets the ground, where it ends up the trunk, and the trunk's radius (voxels; 0 for a
/// vine's root).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Trunk {
    pub x: f32,
    pub z: f32,
    pub ground_y: f32,
    pub top_y: f32,
    pub radius: f32,
}

fn stand_at_host<'a>(host: LarvaHost, hint: Option<Site>, flora: FloraView<'a>) -> Option<&'a Stand> {
    match host {
        LarvaHost::Stand(id) => flora.stand_by_id_near(id, hint),
        LarvaHost::Vine(_) | LarvaHost::Field { .. } => None,
    }
}

/// A stand's trunk radius, voxels: its widest trunk layer's; 0 for a vine or a stand without one.
fn trunk_radius(stand: Option<&Stand>, flora: FloraView<'_>) -> f32 {
    let Some(s) = stand else { return 0.0 };
    flora
        .profile_layers(s)
        .iter()
        .filter(|l| l.kind == cubarium_voxel_flora::LayerKind::Trunk)
        .map(|l| l.radius_v as f32)
        .fold(0.0, f32::max)
}

fn len(points: &[[f32; 3]]) -> f32 {
    points.windows(2).map(|w| norm([w[1][0] - w[0][0], w[1][1] - w[0][1], w[1][2] - w[0][2]])).sum()
}

/// A spiral round `t`'s column at `radius` from `y0` to `y1` (either way), a turn every `turn`
/// voxels of height, arriving at angle `end_angle` when `arrive` (else leaving from it).
fn helix(t: Trunk, y0: f32, y1: f32, radius: f32, turn: f32, angle: f32, arrive: bool, out: &mut Vec<[f32; 3]>) {
    let dy = y1 - y0;
    let turns = dy.abs() / turn.max(0.5);
    let steps = ((turns * 8.0).ceil() as usize).max(1);
    let tau = std::f32::consts::TAU;
    for i in 0..=steps {
        let u = i as f32 / steps as f32;
        // The angle runs so that the spiral's free end is at `angle`.
        let a = if arrive { angle - tau * turns * (1.0 - u) } else { angle + tau * turns * u };
        out.push([t.x + radius * a.cos(), y0 + dy * u, t.z + radius * a.sin()]);
    }
}

/// **A worker trail's route** (world voxels, unwrapped from `nest`): from the nest, down the home
/// trunk (`home`; a vine nest starts on the ground), across the ground on its support faces along
/// the shortest lap, and up the host's trunk to `host.top_y`. A trail on its own tree (`home ==
/// host`) runs the home crown from `host.ground_y` to `host.top_y`. Points are relative to `nest`.
/// The spirals run `margin` voxels beyond each trunk's radius, the ground stretch `lift` voxels
/// above the support faces.
#[allow(clippy::too_many_arguments)]
pub(super) fn route(
    world: &VoxelView<'_>,
    nest: [f32; 3],
    home: Option<Trunk>,
    host: Trunk,
    same_tree: bool,
    margin: f32,
    turn: f32,
    lift: f32,
) -> Route {
    let width = world.config.width as f32;
    let mut pts: Vec<[f32; 3]> = vec![nest];
    if same_tree {
        // The home crown: from the nest down to its foot, then up to its top on the other side
        // of the trunk, so the two spirals interleave.
        let t = Trunk { x: nest[0], z: nest[2], ..host };
        let radius = host.radius + margin;
        let pi = std::f32::consts::PI;
        helix(t, nest[1], host.ground_y, radius, turn, 0.0, true, &mut pts);
        let low = *pts.last().unwrap();
        pts.push([2.0 * nest[0] - low[0], low[1], 2.0 * nest[2] - low[2]]);
        helix(t, host.ground_y, host.top_y, radius, turn, pi, false, &mut pts);
        return Route::from_points(&pts, nest, (0.0, 0.0));
    }
    // The host's column on the lap nearest the nest.
    let dx = relative([nest[0], 0.0, 0.0], [host.x, 0.0, 0.0], width)[0];
    let host = Trunk { x: nest[0] + dx, ..host };
    let start = home.map_or((nest[0], nest[2]), |h| (nest[0] + relative([nest[0], 0.0, 0.0], [h.x, 0.0, 0.0], width)[0], h.z));
    let (gx, gz) = (host.x - start.0, host.z - start.1);
    let toward = gz.atan2(gx);
    let back = toward + std::f32::consts::PI;
    let r_home = home.map_or(0.0, |h| h.radius + margin);
    let r_host = host.radius + margin;
    if let Some(h) = home {
        let t = Trunk { x: start.0, z: start.1, ..h };
        helix(t, nest[1], h.ground_y + lift, r_home, turn, toward, true, &mut pts);
    }
    let ground_from = len(&pts);
    // Across the ground: from the home trunk's foot to the host's, half a voxel a step, each
    // sample on the support face nearest the last one's height; a step up or down climbs at the
    // edge between them.
    let (sx, sz) = match home {
        Some(_) => (start.0 + r_home * toward.cos(), start.1 + r_home * toward.sin()),
        None => start,
    };
    let (ex, ez) = (host.x + r_host * back.cos(), host.z + r_host * back.sin());
    let dist = ((ex - sx).powi(2) + (ez - sz).powi(2)).sqrt();
    let steps = ((dist / 0.5).ceil() as usize).max(1);
    let depth = world.config.depth;
    let mut y = home.map_or(nest[1], |h| h.ground_y) + lift;
    let mut ground: Vec<[f32; 3]> = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let u = i as f32 / steps as f32;
        let (x, z) = (sx + (ex - sx) * u, sz + (ez - sz) * u);
        let zc = (z.floor().max(0.0) as u32).min(depth.saturating_sub(1));
        let standing = (y - lift - 1.0).max(0.0).round() as u32;
        if let Some(s) = world.nearest_support(x.floor() as i64, zc, standing, 6, 6) {
            let ny = s as f32 + 1.0 + lift;
            if ny != y && !ground.is_empty() {
                // Climb at the edge: up or down where the step is.
                let last = *ground.last().unwrap();
                let (mx, mz) = (0.5 * (last[0] + x), 0.5 * (last[2] + z));
                ground.push([mx, y, mz]);
                ground.push([mx, ny, mz]);
            }
            y = ny;
        }
        ground.push([x, y, z]);
    }
    // Keep only the corners: a point between two at its own height on the straight line adds
    // nothing.
    let mut kept: Vec<[f32; 3]> = Vec::with_capacity(ground.len());
    for (i, p) in ground.iter().enumerate() {
        let interior = i > 0 && i + 1 < ground.len() && ground[i - 1][1] == p[1] && ground[i + 1][1] == p[1];
        if !interior {
            kept.push(*p);
        }
    }
    pts.extend(kept);
    let ground_to = len(&pts);
    if host.top_y > host.ground_y + lift {
        helix(host, host.ground_y + lift, host.top_y, r_host, turn, back, false, &mut pts);
    }
    Route::from_points(&pts, nest, (ground_from, ground_to))
}

/// `n` specks rounded onto a ladder of √2 steps (1, 1.4, 2, 2.8, …), so a trail's count moves
/// rarely and then by a step worth a cross-fade.
pub(super) fn ladder(n: f64) -> u16 {
    if !(n >= 0.5) {
        return 0;
    }
    let k = (2.0 * n.log2()).round();
    (2f64.powf(k / 2.0).round()).clamp(1.0, f64::from(u16::MAX)) as u16
}

fn event_emitter(kind: Kind, seed: u32, start_s: f64, life_s: f32, anchor: [f32; 3], to: [f32; 3], count: u16, size_vox: f32, bound_vox: f32, tone: u8) -> Emitter {
    Emitter {
        id: EmitterId(0),
        kind,
        class: Class::Event,
        seed,
        schedule: Schedule::Once { life_s },
        start_s,
        stop_s: None,
        weight: 0.0,
        anchor,
        to,
        path: None,
        count,
        size_vox,
        bound_vox,
        tone,
    }
}

pub(super) fn observe(
    fx: &mut Effects,
    world: &VoxelView<'_>,
    flora: FloraView<'_>,
    fauna: FaunaView<'_>,
    previous: Option<u64>,
) {
    let now = seconds(fauna.tick);
    let v = world.config.voxel_m;
    let width = world.config.width as f32;
    let c = fx.config.colony.clone();
    let event_fade = f64::from(fx.config.event_fade_s.max(0.0));
    // Following puffs: the biter's mouth this tick.
    for i in 0..fx.held.len() {
        if let Some(mut t) = fx.held[i].track {
            if let Some(a) = fauna.animal(t.biter) {
                t.saw(mouth(fauna, a, v, width), now);
                if Some(t) != fx.held[i].track {
                    Arc::make_mut(&mut fx.held)[i].track = Some(t);
                }
            }
        }
    }
    for event in fauna.colony_events {
        let tick = match *event {
            ColonyEvent::Deterred { tick, .. } if fx.config.puff => tick,
            ColonyEvent::Bud { tick, .. } if fx.config.swarm => tick,
            _ => continue,
        };
        if tick > fauna.tick || previous.is_some_and(|t| tick <= t) {
            continue;
        }
        let (mut emitter, track) = match *event {
            ColonyEvent::Deterred { colony, biter, .. } => {
                let life = c.puff_life_s;
                if !(life > 0.0) || c.puff_count == 0 {
                    continue;
                }
                let Some(animal) = fauna.animal(biter) else {
                    continue;
                };
                // Events have ids, not historical poses. Capture the first observed mouth
                // once; after skipped snapshots this approximates the event site.
                let p = mouth(fauna, animal, v, width);
                let bound = look::puff_reach(c.puff_tone, life) + 1.5 * c.puff_size_vox;
                let e = event_emitter(Kind::Puff, seed(tick, colony, biter, 0), seconds(tick), life, p, [0.0; 3], c.puff_count, c.puff_size_vox, bound, c.puff_tone);
                let track = c.puff_follow.then_some(Track { biter, width, prev: p, cur: p, t_cur: now });
                (e, track)
            }
            ColonyEvent::Bud { mother, daughter, from, to, .. } => {
                if !(c.swarm_speed_vox_s > 0.0) || c.swarm_count == 0 {
                    continue;
                }
                // From the mother's nest to the daughter's (their bodies), else their hosts.
                let nest = |id: u64, h: LarvaHost| fauna.animal(id).map(|a| at_pose(a, v, width)).or_else(|| nest_of(h, fauna, flora, v));
                let (Some(a), Some(b)) = (nest(mother, from), nest(daughter, to)) else {
                    continue;
                };
                let d = relative(a, b, width);
                // The cloud travels over the middle 80% of its life.
                let life = (norm(d) / (0.8 * c.swarm_speed_vox_s)).max(2.0);
                let bound = look::swarm_reach(c.swarm_tone, d) + c.swarm_size_vox;
                (event_emitter(Kind::Swarm, seed(tick, mother, daughter, 1), seconds(tick), life, a, d, c.swarm_count, c.swarm_size_vox, bound, c.swarm_tone), None)
            }
        };
        let life = match emitter.schedule {
            Schedule::Once { life_s } => f64::from(life_s),
            Schedule::Repeat { .. } => continue,
        };
        let end = emitter.start_s + life;
        if end <= now {
            continue;
        }
        // Once emits only at start_s. Timestamp its ecological fade before the cohort
        // expires; stop_s still means births stop, never that living particles vanish.
        emitter.stop_s = Some(end - event_fade.min(life * 0.5));
        let shown = emitter.start_s;
        fx.admit_tracked(emitter, Identity::Event, Arc::default(), track, shown);
    }
    if !fx.config.trail {
        return;
    }
    #[cfg(test)]
    {
        fx.grounds_calls += 1;
    }
    let mut seen = std::collections::HashSet::new();
    for ground in colony::grounds(&fauna, &flora, world) {
        let total: f64 = ground.hosts.iter().map(|h| h.kills_per_h.max(0.0)).sum();
        if !(total > 0.0) {
            continue;
        }
        let nest = fauna.animal(ground.colony).map_or_else(|| site(ground.nest), |a| at_pose(a, v, width));
        let home_stand = stand_at_host(ground.home, Some(ground.nest), flora);
        let home_crown = crown(home_stand, flora, v);
        let home = match ground.home {
            LarvaHost::Stand(_) => Some(Trunk { x: nest[0], z: nest[2], ground_y: site(ground.nest)[1], top_y: nest[1], radius: trunk_radius(home_stand, flora) }),
            LarvaHost::Vine(_) | LarvaHost::Field { .. } => None,
        };
        for hunted in &ground.hosts {
            let share = hunted.kills_per_h.max(0.0) / total;
            let same_tree = hunted.host == ground.home;
            let stand = if same_tree { home_stand } else { stand_at_host(hunted.host, Some(hunted.site), flora) };
            let base = site(hunted.site);
            let (ground_y, top_y) = if same_tree {
                match home_crown {
                    Some((lo, hi)) => (lo, hi),
                    None => continue,
                }
            } else {
                (base[1], crown(stand, flora, v).map_or(base[1], |(lo, hi)| 0.5 * (lo + hi)))
            };
            let target = Trunk { x: base[0], z: base[2], ground_y, top_y, radius: trunk_radius(stand, flora) };
            let key: RouteKey = [
                (nest[0] * 4.0) as i32,
                (nest[1] * 4.0) as i32,
                (nest[2] * 4.0) as i32,
                (target.x * 4.0) as i32,
                (target.z * 4.0) as i32,
                target.ground_y.round() as i32,
                target.top_y.round() as i32,
                (target.radius * 4.0) as i32,
            ];
            let id = (ground.colony, hunted.host);
            seen.insert(id);
            let fresh = fx.routes.0.get(&id).is_none_or(|(k, _)| *k != key);
            if fresh {
                let r = route(world, nest, home, target, same_tree, c.trail_bark_vox, c.trail_turn_vox, c.trail_lift_vox);
                fx.routes.0.insert(id, (key, r));
            }
            let r = &fx.routes.0[&id].1;
            let length = r.length;
            if !(length > 0.0) || !(c.trail_speed_vox_s > 0.0) {
                continue;
            }
            let mut count = ladder(ground.workers * share * f64::from(c.trail_specks_per_worker)).min(c.trail_specks_max);
            // Keep the held count while the wanted one is within a step and a half of it.
            if let Some(h) = fx.held.iter().find(|h| h.identity == Identity::Trail(ground.colony, hunted.host) && h.emitter.stop_s.is_none()) {
                let (a, b) = (f64::from(h.emitter.count), f64::from(count));
                if count > 0 && a > 0.0 && (a / b).max(b / a) < 2f64.sqrt() * 1.25 {
                    count = h.emitter.count;
                }
            }
            if count == 0 {
                continue;
            }
            let period = length / c.trail_speed_vox_s;
            let jitter = look::trail_jitter(c.trail_tone);
            let bound = r.radius + jitter + c.trail_size_vox;
            let b = match hunted.host {
                LarvaHost::Stand(id) => id,
                LarvaHost::Vine(id) => id,
                // RS-RIMLING: a patch (never a colony's ground today) by its corner cell.
                LarvaHost::Field { anchor, .. } => (u64::from(anchor.x) << 40) ^ (u64::from(anchor.y) << 20) ^ u64::from(anchor.z),
            };
            let emitter = Emitter {
                id: EmitterId(0),
                kind: Kind::Trail,
                class: Class::Stream,
                seed: seed(0, ground.colony, b, 2),
                schedule: Schedule::Repeat { period_s: period, life_s: period },
                // Births from a period ago: every speck is on its way at first sight, and the
                // weight rises from then (`shown_s`), so the trail fades in whole.
                start_s: now - f64::from(period),
                stop_s: None,
                weight: 0.0,
                anchor: nest,
                to: [r.ground.0, r.ground.1, if c.trail_ground { 1.0 } else { 0.0 }],
                path: None,
                count,
                size_vox: c.trail_size_vox,
                bound_vox: bound,
                tone: c.trail_tone,
            };
            let points = r.points.clone();
            fx.admit_tracked(emitter, Identity::Trail(ground.colony, hunted.host), points, None, now);
        }
    }
    fx.routes.0.retain(|id, _| seen.contains(id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_voxel::{Command as WorldCommand, Config, Material, World};

    /// A flat floor of soil at y = 1 with a 2-high step up at x >= 20, `width` round.
    fn floor(width: u32) -> World {
        let mut w = World::empty(Config { width, height: 32, depth: 8, voxel_m: 0.125, ..Config::default() });
        for x in 0..width {
            for z in 0..8 {
                let top = if (20..30).contains(&x) { 3 } else { 1 };
                for y in 1..=top {
                    w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
                }
            }
        }
        w
    }

    fn close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
        norm([a[0] - b[0], a[1] - b[1], a[2] - b[2]]) <= tol
    }

    #[test]
    fn a_trail_runs_from_the_nest_down_the_trunk_across_the_ground_and_up_the_host() {
        let w = floor(64);
        let view = w.view();
        let (r, turn) = (0.75, 6.0);
        let nest = [10.5, 14.0, 4.5];
        let home = Trunk { x: 10.5, z: 4.5, ground_y: 2.0, top_y: 14.0, radius: 0.0 };
        let host = Trunk { x: 40.5, z: 4.5, ground_y: 2.0, top_y: 12.0, radius: 0.0 };
        let route = route(&view, nest, Some(home), host, false, r, turn, 0.0);
        let abs: Vec<[f32; 3]> = route.points.iter().map(|p| [p[0] + nest[0], p[1] + nest[1], p[2] + nest[2]]).collect();
        assert!(close(abs[0], nest, 1e-5), "starts at the nest");
        // Down the home trunk on its bark, to its foot.
        let (g0, g1) = route.ground;
        assert!(g0 > 12.0 - 1e-3 && g1 > g0, "{:?}", route.ground);
        let foot = abs.iter().find(|p| (p[1] - 2.0).abs() < 1e-4).expect("reaches the home foot");
        assert!(((foot[0] - 10.5).hypot(foot[2] - 4.5) - r).abs() < 1e-3, "on the bark: {foot:?}");
        // Across the ground: every point between the trunks stands on a support face top.
        for p in abs.iter().filter(|p| p[0] > 11.5 && p[0] < 39.5) {
            let on_step = (20.0..30.0).contains(&p[0]);
            let x = p[0].floor();
            let top = if on_step || ((x - 20.0).abs() < 1.0 || (x - 30.0).abs() < 1.0) { [2.0, 4.0] } else { [2.0, 2.0] };
            assert!(p[1] == top[0] || p[1] == top[1], "off the ground at {p:?}");
        }
        assert!(abs.iter().any(|p| p[1] == 4.0), "climbs the step");
        // Up the host to its crown, ending on its bark.
        let end = *abs.last().unwrap();
        assert!((end[1] - 12.0).abs() < 1e-4, "{end:?}");
        assert!(((end[0] - 40.5).hypot(end[2] - 4.5) - r).abs() < 1e-3, "{end:?}");
        // Continuous: the spirals step finely; on the ground only straight runs at one height
        // are long (a corner is kept wherever the height changes).
        for p in abs.windows(2) {
            assert!(close(p[0], p[1], 2.5) || p[0][1] == p[1][1], "a gap {:?} -> {:?}", p[0], p[1]);
        }
    }

    #[test]
    fn a_trail_across_the_seam_stays_continuous_on_the_short_lap() {
        let w = floor(64);
        let view = w.view();
        let nest = [60.5, 10.0, 4.5];
        let home = Trunk { x: 60.5, z: 4.5, ground_y: 2.0, top_y: 10.0, radius: 0.0 };
        // The host at x = 4.5 is 8 voxels away across x = W, not 56 back.
        let host = Trunk { x: 4.5, z: 4.5, ground_y: 2.0, top_y: 6.0, radius: 0.0 };
        let route = route(&view, nest, Some(home), host, false, 0.75, 6.0, 0.0);
        let end = *route.points.last().unwrap();
        assert!((end[0] - 8.0).abs() < 1.0, "relative end {end:?}");
        for p in route.points.windows(2) {
            assert!((p[1][0] - p[0][0]).abs() < 9.0, "a jump across the seam {:?} -> {:?}", p[0], p[1]);
        }
        assert!(route.points.iter().all(|p| p[0] > -2.0 && p[0] < 10.0));
    }

    #[test]
    fn a_trail_on_its_own_tree_runs_the_crown() {
        let w = floor(64);
        let view = w.view();
        let nest = [10.5, 14.0, 4.5];
        let host = Trunk { x: 10.5, z: 4.5, ground_y: 11.0, top_y: 17.0, radius: 0.0 };
        let route = route(&view, nest, Some(host), host, true, 0.75, 6.0, 0.0);
        let ys: Vec<f32> = route.points.iter().map(|p| p[1] + nest[1]).collect();
        assert_eq!(route.points[0], [0.0; 3], "starts at the nest");
        let low = ys.iter().copied().fold(f32::INFINITY, f32::min);
        assert!((low - 11.0).abs() < 1e-4 && (ys.last().unwrap() - 17.0).abs() < 1e-4, "{ys:?}");
        assert_eq!(route.ground, (0.0, 0.0));
    }

    #[test]
    fn the_specks_ladder_moves_in_steps_and_grows_with_its_input() {
        assert_eq!(ladder(0.0), 0);
        assert_eq!(ladder(1.0), 1);
        let mut prev = 0;
        for i in 1..400 {
            let n = ladder(f64::from(i) * 0.25);
            assert!(n >= prev, "monotone at {i}");
            prev = n;
        }
        let steps: std::collections::BTreeSet<u16> = (1..400).map(|i| ladder(f64::from(i) * 0.25)).collect();
        assert!(steps.len() < 20, "few steps over 0..100: {steps:?}");
    }

    #[test]
    fn a_following_puff_moves_with_the_frame_clock_and_across_the_seam() {
        let mut t = Track { biter: 1, width: 64.0, prev: [63.0, 2.0, 4.0], cur: [63.0, 2.0, 4.0], t_cur: 1.0 };
        t.saw([1.0, 2.0, 4.0], 1.05);
        // Half a tick after: halfway along the 2-voxel step across x = W.
        let mid = t.at(1.05 + 0.5 / f64::from(TICK_HZ));
        assert!((mid[0] - 0.0).abs() < 1e-3 || (mid[0] - 64.0).abs() < 1e-3, "{mid:?}");
        assert_eq!(t.at(1.05), [63.0, 2.0, 4.0]);
        assert_eq!(t.at(2.0), [1.0, 2.0, 4.0]);
    }
}

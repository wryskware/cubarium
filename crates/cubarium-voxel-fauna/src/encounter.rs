//! The physical encounter query: what a body at a pose on a support face can stand on,
//! reach with its mouth and see.
//!
//! Read-only. Nothing here runs in a tick; every function is the *same rule* the live
//! path uses, exposed so a diagnostic can ask it of a face nobody is standing on and of
//! a body size nobody has yet. The contract these helpers serve is
//! `design/voxel-encounter-contract-2026-09-21.md`; the decisions they are measured
//! against are `design/handoffs/voxel-organism-decisions-2026-09-21.md`.
//!
//! Two things are deliberately *not* re-derived here:
//!
//! - **Mouth acceptance** is [`crate::body::foliage_stands_touching`], the scan behind
//!   the live [`crate::body::mouth_foliage_stand`]: a foliage-bearing stand whose one
//!   crown disc of cells sits at an accepted layer and covers a mouth column. Only the
//!   layer range is handed in, because the crown is one cell thick and any band over the
//!   standing surface therefore selects a contiguous run of layers.
//! - **Where a body may stand** is the predicate the seeder's `browser_faces` and the
//!   tick's `faces_in_column` both use: a support face, wadeable water, and
//!   [`Body::headroom_voxels`] voxels of void over it — the body's own height.
//!
//! A founder body changes its standing layer by at most its lineage's step up or down
//! ([`crate::FounderPhysiology::step_limits`]; `design/handoffs/voxel-founder-step-2026-09-22.md`),
//! or — a shredder — by climbing a terrain wall, so the walkable
//! neighbourhood of a founder is what [`route_components`] computes, from the one shared
//! rule in `cubarium_voxel::walk` plus the wall rule, for this crate, the seeder and the
//! observer alike.

use rustc_hash::FxHashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FloraView, Site, Stand};

use crate::body::{Body, has_headroom, mouth_columns, mouth_crown_layers};
use crate::senses::{self, ConeOccupancy};
use crate::{ConeHit, Diet, FaunaView, Pose};

/// How many headings a face is asked about when the question is "from *some* pose here".
///
/// The mouth region's furthest probe is `2 · footprint_radius + reach` from the body's
/// centre — 0.5625 m for the adult browser, 0.22 m for the shredder — so a
/// five-degree turn moves it by at most 0.05 m, under half a 0.125 m voxel. Seventy-two
/// headings therefore enumerate the union of mouth columns a body standing on one face
/// could cover, short of a column the region only clips at a corner for less than five
/// degrees; the acceptance rule is a pure OR over headings, so the union may be tested
/// in one call.
pub const HEADING_SAMPLES: usize = 72;

/// The standing surface of a support face, in metres: `Site.y` indexes the **solid**
/// support cell, so the surface a body stands on is its top
/// (`crates/cubarium-voxel/src/world.rs`, `is_support`; audit §1).
pub fn surface_m(standing_y: u32, voxel_m: f64) -> f64 {
    (f64::from(standing_y) + 1.0) * voxel_m
}

/// Every face a body of these dimensions could stand on, in `(y, x, z)` order.
///
/// The predicate is the seeder's and the tick's, not a new one: a support face, no more
/// than `wade_depth_m` of standing water on it, and [`Body::headroom_voxels`] voxels of
/// void over it ([`crate::body::has_headroom`]).
pub fn standable_faces(view: &VoxelView<'_>, body: &Body, wade_depth_m: f64) -> Vec<Site> {
    let c = view.config;
    let room = body.headroom_voxels(c.voxel_m);
    let mut by_y: Vec<Vec<Site>> = (0..c.height).map(|_| Vec::new()).collect();
    for x in 0..c.width {
        let xi = i64::from(x);
        for z in 0..c.depth {
            for y in view.supports_in_column(xi, z) {
                if view.water_depth_m(xi, y, z) > wade_depth_m {
                    continue;
                }
                if !has_headroom(view, xi, y, z, room) {
                    continue;
                }
                by_y[y as usize].push(Site { x, y, z });
            }
        }
    }
    by_y.into_iter().flatten().collect()
}

/// The mouth columns of one pose: [`crate::body::mouth_columns`], exposed.
pub fn mouth_columns_at(view: &VoxelView<'_>, pose: &Pose, body: &Body) -> Vec<(i64, u32)> {
    mouth_columns(view, pose, body)
}

/// The union of mouth columns over every heading a body standing on `face` could take.
///
/// The body is placed where the model places one on a face, [`Pose::at_site`], and the
/// heading swept in [`HEADING_SAMPLES`] equal steps.
pub fn mouth_columns_from_face(view: &VoxelView<'_>, face: Site, body: &Body) -> Vec<(i64, u32)> {
    let v = view.config.voxel_m;
    let width = i64::from(view.config.width);
    // Every mouth column lies within `2r + reach` of the face (the tip's far corner), so
    // the union is deduplicated on a small window around the face rather than by a scan
    // of the list so far (which was 70 % of a wide world's founding check). Same columns,
    // same first-seen order.
    let half = ((2.0 * body.footprint_radius() + body.mouth_reach_m) / v).ceil() as i64 + 2;
    let side = (2 * half + 1) as usize;
    let mut seen = vec![false; side * side];
    let (cx, cz) = (i64::from(face.x), i64::from(face.z));
    let mut cols: Vec<(i64, u32)> = Vec::new();
    for k in 0..HEADING_SAMPLES {
        let heading = std::f64::consts::TAU * (k as f64) / (HEADING_SAMPLES as f64);
        let mut pose = Pose::at_site(face, v);
        pose.heading_rad = heading;
        crate::body::mouth_columns_each(view, &pose, body, |entry| {
            let mut dx = crate::body::wrap_x(entry.0 - cx, width);
            if dx > width / 2 {
                dx -= width;
            }
            let dz = view.config.wrap().dz(cz, i64::from(entry.1));
            if dx.abs() <= half && dz.abs() <= half {
                let at = (dz + half) as usize * side + (dx + half) as usize;
                if !seen[at] {
                    seen[at] = true;
                    cols.push(entry);
                }
            } else if !cols.contains(&entry) {
                cols.push(entry);
            }
        });
    }
    cols
}

/// The crown layers the implemented mouth accepts from `standing_y`:
/// [`crate::body::mouth_crown_layers`], exposed. Since 2026-09-22 this **is** the metre
/// band of [`band_crown_layers`], so the two no longer name different arms.
pub fn mouth_crown_layers_at(standing_y: u32, body: &Body, voxel_m: f64) -> RangeInclusive<i64> {
    mouth_crown_layers(standing_y, body, voxel_m)
}

/// The crown layers a **metre band** `[0, ceiling_m]` over the standing surface reaches:
/// [`band_layers`] with no floor.
pub fn band_crown_layers(standing_y: u32, voxel_m: f64, ceiling_m: f64) -> RangeInclusive<i64> {
    band_layers(standing_y, voxel_m, 0.0, ceiling_m)
}

/// The crown layers a **metre band** `[floor_m, ceiling_m]` over the standing surface
/// reaches.
///
/// A crown is one cell thick at layer `L`, so its physical slab is
/// `[L·v, (L+1)·v]`; the band selects every `L` whose slab overlaps it by a positive
/// amount. A touch at exactly the floor or the ceiling is not an overlap (audit §2: "a
/// boundary touch alone contributes no stock"). A band that reaches nothing comes back
/// empty.
pub fn band_layers(
    standing_y: u32,
    voxel_m: f64,
    floor_m: f64,
    ceiling_m: f64,
) -> RangeInclusive<i64> {
    let base = i64::from(standing_y) + 1;
    let empty = base..=(base - 1);
    let q = ceiling_m / voxel_m;
    if !q.is_finite() || q <= 0.0 {
        return empty;
    }
    // The lowest slab `[k·v, (k+1)·v]` reaching above the floor: `k = floor(floor / v)`.
    let f = (floor_m / voxel_m).max(0.0);
    if !f.is_finite() {
        return empty;
    }
    let lo = base + f.floor() as i64;
    let hi = base + (q.ceil() as i64) - 1;
    if hi < lo { empty } else { lo..=hi }
}

/// Every foliage-bearing stand whose crown cells sit at a layer in `layers`, covers one
/// of `cols`, and whose tissue `diet` accepts — the live mouth's own scan, with the
/// layer range and the diet handed in.
///
/// An observer measuring what physically stands in a band asks with [`Diet::ANY`]; a
/// mouth asks with its own ([`Diet::of`]), because since decisions §3 reach and
/// permission are different questions and a glowcap cap answers them differently.
pub fn foliage_stands_in_layers(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    cols: &[(i64, u32)],
    layers: &RangeInclusive<i64>,
    diet: Diet,
) -> Vec<(Site, f64)> {
    crate::body::foliage_stands_touching(fv, view, cols, layers, diet)
}

/// What a mouth over `cols` whose band selects `layers` can take from one stand,
/// **per foliage layer**: `(index among the stand's foliage layers, stock)`, bottom-up.
///
/// This is what closes package 0's "could not measure 1" (within-stand shares): an
/// observer can now say that a browser reaches an adult bloomcrown's rosette and not
/// its crown, rather than that it reaches the stand or does not
/// (`design/handoffs/voxel-edible-stock-2026-09-21.md`, integration note).
pub fn reachable_layers_of(
    fv: &FloraView<'_>,
    view: &VoxelView<'_>,
    stand: &Stand,
    cols: &[(i64, u32)],
    layers: &RangeInclusive<i64>,
) -> Vec<(usize, f64)> {
    crate::body::reachable_layers(fv, view, stand, cols, layers)
}

/// The `(x, z)` columns one **layer** covers, by the same disc rule the mouth and the
/// cone both use — its own radius, which is a fraction of the crown's.
pub fn layer_columns(
    view: &VoxelView<'_>,
    stand: &Stand,
    layer: &cubarium_voxel_flora::StandLayer,
) -> Vec<(u32, u32)> {
    let c = view.config;
    let span = layer.radius_v.floor() as i64;
    let r2 = layer.radius_v * layer.radius_v;
    let mut out = Vec::new();
    if c.topology.wraps_z() {
        for z in c.wrap().z_span(stand.site.z, span as u32).iter() {
            for x in c.wrap().x_span(stand.site.x, span as u32).iter() {
                let dx = c.wrap().dx(i64::from(stand.site.x), i64::from(x));
                let dz = c.wrap().dz(i64::from(stand.site.z), i64::from(z));
                if (dx * dx + dz * dz) as f64 <= r2 { out.push((x, z)); }
            }
        }
        return out;
    }
    for dz in -span..=span {
        for dx in -span..=span {
            if (dx * dx + dz * dz) as f64 > r2 {
                continue;
            }
            let z = i64::from(stand.site.z) + dz;
            let Some(z) = c.wrap().z(z) else { continue; };
            let x = (i64::from(stand.site.x) + dx).rem_euclid(i64::from(c.width));
            out.push((x as u32, z as u32));
        }
    }
    out
}

/// The layer a stand's crown disc of cells sits at: `site.y + crown_voxels(wood)`.
///
/// **Since plants have layers this is the stand's *topmost* foliage cell and not the
/// whole of where its foliage is** — an adult bloomcrown also holds a basal rosette
/// three cells below it. Kept because it is the pre-layer geometry the "Edible stock,
/// 2026-09-21" measurements were taken with; a caller that wants the whole plant asks
/// [`FloraView::layers`] or [`reachable_layers_of`]
/// (`design/voxel-encounter-contract-2026-09-21.md` §8).
pub fn crown_layer(fv: &FloraView<'_>, stand: &Stand) -> i64 {
    i64::from(stand.site.y)
        + i64::from(
            fv.config
                .species(stand.species)
                .crown_voxels(stand.wood, fv.config.voxel_m),
        )
}

/// The stand's foliage slab in **metres above the world floor**: the one cell-thick disc
/// the model actually holds, `[L·v, (L+1)·v]`.
pub fn crown_slab_m(fv: &FloraView<'_>, stand: &Stand, voxel_m: f64) -> (f64, f64) {
    let l = crown_layer(fv, stand) as f64;
    (l * voxel_m, (l + 1.0) * voxel_m)
}

/// The `(x, z)` columns a stand's crown disc covers, by the same disc rule the mouth and
/// the cone both use. **Pre-layer geometry**, as [`crown_layer`]: one layer's own
/// columns are [`layer_columns`].
pub fn crown_columns(fv: &FloraView<'_>, view: &VoxelView<'_>, stand: &Stand) -> Vec<(u32, u32)> {
    let c = view.config;
    let sc = fv.config.species(stand.species);
    let radius = sc.crown_radius(stand.wood, fv.config.voxel_m).max(0.0);
    let span = radius.floor() as i64;
    let r2 = radius * radius;
    let mut out = Vec::new();
    if c.topology.wraps_z() {
        for z in c.wrap().z_span(stand.site.z, span as u32).iter() {
            for x in c.wrap().x_span(stand.site.x, span as u32).iter() {
                let dx = c.wrap().dx(i64::from(stand.site.x), i64::from(x));
                let dz = c.wrap().dz(i64::from(stand.site.z), i64::from(z));
                if (dx * dx + dz * dz) as f64 <= r2 { out.push((x, z)); }
            }
        }
        return out;
    }
    for dz in -span..=span {
        for dx in -span..=span {
            if (dx * dx + dz * dz) as f64 > r2 {
                continue;
            }
            let z = i64::from(stand.site.z) + dz;
            let Some(z) = c.wrap().z(z) else { continue; };
            let x = (i64::from(stand.site.x) + dx).rem_euclid(i64::from(c.width));
            out.push((x as u32, z as u32));
        }
    }
    out
}

/// Where the eye is, in metres: the body's column and `0.8 × height` over the standing
/// surface ([`crate::senses::cone_origin`], exposed).
pub fn eye_origin_m(
    view: &VoxelView<'_>,
    pose: &Pose,
    standing_y: u32,
    body: &Body,
) -> (f64, f64, f64) {
    senses::cone_origin(view, pose, standing_y, body)
}

/// An eye a stated height in **metres above the standing surface**, for a diagnostic
/// measuring an arm the model does not run. The live eye is [`eye_origin_m`].
pub fn eye_above_surface_m(
    pose: &Pose,
    standing_y: u32,
    voxel_m: f64,
    height_m: f64,
) -> (f64, f64, f64) {
    (pose.x, surface_m(standing_y, voxel_m) + height_m, pose.z)
}

/// One ray's unit direction from a heading, a yaw and a pitch in degrees
/// ([`crate::senses::ray_direction`], exposed).
pub fn ray_direction_deg(heading_rad: f64, yaw_deg: f64, pitch_deg: f64) -> (f64, f64, f64) {
    senses::ray_direction(heading_rad, yaw_deg, 0.0, pitch_deg)
}

/// The occlusion map a cone marches against, built once and marched many times.
pub struct SightMap {
    occupancy: ConeOccupancy,
}

impl SightMap {
    /// Build it. `pools_occlude` is `true` for the live rule — since contract v2 a ground
    /// pool blocks a ray only below its physical height (D3) — and `false` for a
    /// diagnostic arm with no pools at all.
    pub fn new(
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        av: &FaunaView<'_>,
        pools_occlude: bool,
    ) -> SightMap {
        SightMap {
            occupancy: senses::cone_occupancy_with(view, fv, av, pools_occlude),
        }
    }

    /// March one ray and name its first hit, with the cell it struck. The march — the
    /// cell-exact traversal and the order of the occlusion tests — is the live cone's.
    pub fn first_hit(
        &self,
        view: &VoxelView<'_>,
        observer_id: u64,
        origin_m: (f64, f64, f64),
        dir: (f64, f64, f64),
        range_m: f64,
    ) -> Option<(f64, ConeHit, usize)> {
        senses::ray_first_hit_cell(view, &self.occupancy, observer_id, origin_m, dir, range_m)
            .map(|(distance, fine, cell)| (distance, crate::cone_hit_of(fine), cell))
    }
}

/// The connected components of a set of standing faces under a **symmetric step**.
///
/// One function, one rule: `cubarium_voxel::walk::components`, with `climb` a step in
/// whole voxels. A founder lineage's own components are [`route_components`]' (its step
/// up and down, and its walls). Face-neighbouring
/// columns join when their standing layers differ by at most that, `x` wrapping and the
/// strip's `z` ends walls. The observer (`voxel_edible_stock`), the seeder's
/// feeding-face adjacency (`crates/cubarium/src/voxel/habitat.rs`, `browser_faces`) and
/// the generator's ring gate all go through it.
///
/// Returns a component id per face, in the order of `faces`.
pub fn walkable_components(faces: &[Site], width: u32, climb: u32) -> Vec<usize> {
    let cells: Vec<(u32, u32, u32)> = faces.iter().map(|f| (f.x, f.y, f.z)).collect();
    cubarium_voxel::walk::components(&cells, width, climb)
}

/// How a lineage's standable faces join into walkable components.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteRule {
    /// Its step up and down, whole voxels.
    pub step: crate::StepLimits,
    /// Whether it goes up and down terrain walls.
    pub climbs_walls: bool,
    /// **DOOR-ROUTE: whether it passes doors** ([`crate::Founder::passes_doors`]: the
    /// colonist alone). Its standable faces and components are read off
    /// [`crate::passage_view`], a door void; for every other lineage a door is solid.
    pub passes_doors: bool,
}

/// The walkable components of `faces` under a lineage's [`RouteRule`], in the order of
/// `faces`.
///
/// **Undirected, by mutual reachability**: a component is a set of faces every one of
/// which a body can walk to from every other, so two neighbouring faces join only when
/// the rise between them is within both the step up and the step down
/// ([`crate::StepLimits::mutual`]) — a browser's 0.5 m riser, which it can step down but
/// not up, is two components. A climber's wall joins its foot to its top when
/// [`crate::wall_ascent`] says the face can be climbed from the foot; the wall rule's
/// descent is its exact mirror, so the edge goes both ways. The column rule alone: the live
/// body also checks its disc along the face, which a route map does not.
pub fn route_components(
    view: &VoxelView<'_>,
    faces: &[Site],
    rule: RouteRule,
    headroom: u32,
) -> Vec<usize> {
    let open = crate::passage_view(view, rule.passes_doors);
    let view = &open;
    let c = view.config;
    let cells: Vec<(u32, u32, u32)> = faces.iter().map(|f| (f.x, f.y, f.z)).collect();
    let mut links: Vec<(usize, usize)> = Vec::new();
    if rule.climbs_walls {
        let index: FxHashMap<Site, usize> =
            faces.iter().enumerate().map(|(i, f)| (*f, i)).collect();
        for (i, f) in faces.iter().enumerate() {
            for dir in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let crate::Face::Climb(top) =
                    crate::wall_ascent(view, i64::from(f.x), f.y, f.z, dir, headroom, rule.step.up)
                else {
                    continue;
                };
                let to = Site {
                    x: (i64::from(f.x) + dir.0).rem_euclid(i64::from(c.width)) as u32,
                    y: top,
                    z: (i64::from(f.z) + dir.1) as u32,
                };
                if let Some(&j) = index.get(&to) {
                    links.push((i, j));
                }
            }
        }
    }
    cubarium_voxel::walk::components_linked(&cells, c.width, rule.step.mutual(), &links)
}

/// A founder lineage's **walking route graph** (bellwing3 item 1; on the disc rule since
/// bellwing4): the graph [`founding_faces`] builds for its adult body — a face is a node
/// when the disc (its footprint plus `margin_m`) stands clear at the face's centre, and two
/// neighbouring nodes within the mutual step are joined when the disc is also clear at the
/// midpoint, standing on either layer; a climber's walls join as in [`route_components`] —
/// with its edges kept so a route can be walked: route distances
/// ([`RouteGraph::distances`]), the next node toward a goal ([`RouteGraph::next_toward`])
/// and whether a straight line is walkable ([`RouteGraph::walk_line`]). The column rule
/// let a 1.4 m chorister's route run up stairs and gaps its body does not fit.
/// **DROP**: a trapped body's jump down ([`RouteGraph::drop_way`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropWay {
    /// The pocket face it jumps from.
    pub from: Site,
    /// The face it lands on.
    pub land: Site,
    /// The column it jumps out over, next to `from` (on `from`'s layer).
    pub edge: Site,
    /// The first face of its walk to `from` (`from` itself when it stands there).
    pub first: Site,
    /// Where in `land`'s column it comes down ([`DROP_LANDINGS`], [`DropWay::landing`]).
    pub at: u8,
}

/// **SP-CRAVE: a jump into water** ([`RouteGraph::drop_way_into`]): the highest drop to the
/// water's surface it takes, metres, and whether a body landing on a face under water deeper
/// than it wades gets out of it ([`crate::RouteGraph::wade_way`], the wade-out's way).
pub struct WaterDrop<'a> {
    pub reach_m: f64,
    pub out: &'a dyn Fn(Site) -> bool,
}

/// SP-STUCK-2: the jumps after the first a trapped body's way down may take
/// ([`RouteGraph::drop_way`]): one, a jump in two. A cost bound, not a knob.
pub const DROP_HOPS: u32 = 1;

/// SP-STUCK: the points of its landing column a jump down may come down on, as offsets from
/// the column's centre to its sides (×½ voxel, less a hair): the centre, then each side, then
/// each corner. On a terraced slope every face is a voxel deep with a riser behind it, and a
/// disc wider than half a voxel centred on one stands in that riser; it lands pressed against
/// it instead, as a body walking up to a wall stands.
pub const DROP_LANDINGS: [(i8, i8); 9] = [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

/// How deep in solid a landing point may leave the disc ([`DROP_LANDINGS`]), metres: the hair
/// it stops short of the column's side by, a float tolerance (the motor's own escape lets a
/// body step out of a wall it is caught in, no deeper), not a knob.
const LANDING_TOLERANCE_M: f64 = 1e-6;

/// The point in `land`'s column of [`DROP_LANDINGS`]`[at]`, at `voxel_m` on a ring `width`
/// columns round.
pub fn drop_landing(land: Site, at: u8, voxel_m: f64, width: u32) -> (f64, f64) {
    let (ox, oz) = DROP_LANDINGS.get(usize::from(at)).copied().unwrap_or((0, 0));
    let s = 0.5 * voxel_m - 1e-9;
    let x = (f64::from(land.x) + 0.5) * voxel_m + f64::from(ox) * s;
    (x.rem_euclid(f64::from(width) * voxel_m), (f64::from(land.z) + 0.5) * voxel_m + f64::from(oz) * s)
}

impl DropWay {
    /// The point it comes down on ([`drop_landing`]).
    pub fn landing(&self, voxel_m: f64, width: u32) -> (f64, f64) {
        drop_landing(self.land, self.at, voxel_m, width)
    }
}

/// **PATH-S0: a face's canonical key**, packed `(y, x, z)`: it orders faces exactly as a
/// graph numbers its nodes today (`standable_faces`' loop order), and it does not depend on
/// how a graph numbers them. Every pick among equal candidates on a route graph breaks the
/// tie by this key, never by node index, so a graph numbered another way (a chunked build)
/// gives the same answers.
pub fn site_key(site: Site) -> u64 {
    debug_assert!(site.x < 1 << 21 && site.y < 1 << 21 && site.z < 1 << 21, "{site:?} fits the packed key");
    (u64::from(site.y) << 42) | (u64::from(site.x) << 21) | u64::from(site.z)
}

/// **PATH-S0: a walkable component's id**: the canonical key ([`site_key`]) of its lowest
/// `(y, x, z)` face. Opaque: compare, hash and order ids; never index by one. It orders as
/// the node index of that face did (the id before PATH-S0), so maps keyed by component
/// iterate in the same order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentId(u64);

const _: () = assert!(usize::BITS >= 64, "a component label holds a packed site key");

impl ComponentId {
    /// The id of the component whose lowest face is `site`.
    pub fn of_lowest(site: Site) -> ComponentId {
        ComponentId(site_key(site))
    }

    /// The id as a plain label, for the maps keyed by `usize` that a [`RouteMap`] relabelled
    /// by a route graph's components shares (`habitat::route_map_on_graph`). Canonical like
    /// the id; never `usize::MAX` (those maps' sentinel).
    pub fn label(self) -> usize {
        self.0 as usize
    }
}

impl std::fmt::Display for ComponentId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (y, x, z) = (self.0 >> 42, (self.0 >> 21) & ((1 << 21) - 1), self.0 & ((1 << 21) - 1));
        write!(f, "c({x},{y},{z})")
    }
}

/// **PATH-S0: the minimal arc of a ring `width` columns round covering the columns `cols`**
/// (any order, repeats allowed; sorted in place), in columns: the ring less its largest gap
/// between occupied columns. 0 for one column, `width - 1` for every column.
pub fn covering_arc(cols: &mut [u32], width: u32) -> u32 {
    if cols.is_empty() {
        return 0;
    }
    cols.sort_unstable();
    let gap = cols.windows(2).map(|p| p[1] - p[0]).max().unwrap_or(0).max(cols[0] + width - cols[cols.len() - 1]);
    width - gap
}

/// **PATH-S0, row order** (plan §8.2): the key an entry `n` of row `i` was pushed under, from
/// Sites alone, so a build that numbers nodes another way can sort its rows into today's.
///
/// - **Step band** (`climb` false): `(key(p), dir, far.y)`, `p` the end that has the other
///   as its `+x` (dir 0, across the ring's seam) or `+z` (dir 1) neighbour and `far` the
///   other end: `raw` walks the nodes in key order, each one's `+x` then `+z` column,
///   ascending layer, pushing the edge into both ends' rows.
/// - **Climb band** (`climb` true), after every step entry: `(key(p), dir)`, `p` the wall's
///   foot (the lower end) and `dir` its index in `+x, -x, +z, -z` toward the top.
///
/// Rows of a derived graph ([`RouteTerrain::graph`]) keep the order, less the dropped nodes.
#[cfg(test)]
pub fn row_entry_key(i: Site, n: Site, width: u32, climb: bool) -> (u64, u8, u32) {
    let next = |a: u32| (a + 1) % width.max(1);
    // Rows contain face-adjacent columns. A jump from the last z row to zero is +z;
    // on a ring only the ordinary +1 case can occur. Torus depths are at least four.
    let next_z = |from: u32, to: u32| to == from + 1 || (to == 0 && from > 1);
    if climb {
        let (p, q) = if i.y < n.y { (i, n) } else { (n, i) };
        let dir = if q.z == p.z {
            if q.x == next(p.x) { 0 } else { 1 }
        } else if next_z(p.z, q.z) {
            2
        } else {
            3
        };
        return (site_key(p), dir, 0);
    }
    if n.z == i.z && n.x == next(i.x) {
        (site_key(i), 0, n.y)
    } else if n.x == i.x && next_z(i.z, n.z) {
        (site_key(i), 1, n.y)
    } else if i.z == n.z && i.x == next(n.x) {
        (site_key(n), 0, i.y)
    } else {
        (site_key(n), 1, i.y)
    }
}

/// [`row_entry_key`] holds: each row's step band (its first `step_band[i]` entries) and its
/// climb band each come in strictly increasing key order. Rings under 3 columns, where a
/// column's `+x` and `-x` neighbours coincide, are not checked.
fn debug_assert_row_order(faces: &[Site], rows: &Csr, step_band: &[usize], wrap: cubarium_voxel::Wrap) {
    if wrap.width < 3 {
        return;
    }
    for (i, &band) in step_band.iter().enumerate() {
        let row = &rows[i];
        let (steps, climbs) = row.split_at(band);
        let ok = |band: &[usize], climb: bool| {
            band.windows(2).all(|p| crate::route_l0::row_key(faces[i], faces[p[0]], wrap, climb) < crate::route_l0::row_key(faces[i], faces[p[1]], wrap, climb))
        };
        debug_assert!(ok(steps, false) && ok(climbs, true), "row {i} {:?} out of PATH-S0 order: {row:?}", faces[i]);
    }
}

/// [`RouteGraph`]'s x extent of a component spanning half the ring or more
/// ([`RouteGraph::island`] never reads it: any such component is wider than its square).
pub const EXTENT_WIDE: u32 = u32::MAX;

/// PATH-S4: a lineage's live walking graph is its terrain graph with the nodes under water
/// deeper than the adult wades masked ([`RouteGraph::rewet`], `route_wet`): `faces`,
/// `components` and every node number are the terrain graph's, masked nodes included
/// ([`RouteGraph::is_node`], [`RouteGraph::nodes`], [`RouteGraph::node_count`]); every query
/// skips a masked node. A graph built from the world masks none.
#[derive(Clone, Debug)]
pub struct RouteGraph {
    /// The nodes: faces the disc stands clear on, in [`site_key`] order (masked nodes
    /// included; shared with the terrain graph and every graph derived from it).
    pub faces: Arc<[Site]>,
    /// The walkable component of each node (a masked node's is on no component), each
    /// component's node count and extent ([`route_wet::Components`]). LS-SLOW: the extent is
    /// [`RouteGraph::island`]'s reading without its walk. PATH-S0, canonical: x is the
    /// minimal arc of the ring covering the component's columns ([`covering_arc`]),
    /// [`EXTENT_WIDE`] at half the ring or more; z is `max - min`.
    pub components: route_wet::Components,
    index: Arc<NodeIndex>,
    /// Each node's neighbours (the step edges the disc passes, and a climber's walls).
    adj: Arc<Csr>,
    /// ROUTE-WALK: the edges a straight line may cross ([`RouteGraph::walk_line`]), when
    /// narrower than `adj`: between nodes where the disc grown by the line margin also
    /// stands clear, with that disc clear at the midpoint too. `None`: every edge.
    lines: Option<Arc<Csr>>,
    /// PATH-S4: the nodes masked for their water, one bit each; `None`: none.
    wet: Option<route_wet::CowVec<u64>>,
    /// The nodes not masked.
    live: usize,
    /// Whether `faces` ascend in [`site_key`] (the local component repair reads it).
    sorted: bool,
    climb: u32,
    width: u32,
    depth: u32,
    /// The world's topology (WRAP-CORE): part of the graph's shape, so a ring's graph is never
    /// carried onto a torus of the same size.
    wrap_z: bool,
    voxel_m: f64,
    /// PATH-S5: its versions, when [`crate::Fauna::routes`] handed it out ([`route_ver`]);
    /// `None` for a graph built from the world or derived and not yet stamped.
    pub(crate) stamp: Option<Arc<route_ver::Stamp>>,
}

#[path = "route_wet.rs"]
pub mod route_wet;

#[path = "route_ver.rs"]
pub(crate) mod route_ver;

pub(crate) mod route_history;

#[path = "route_splice.rs"]
pub(crate) mod route_splice;

/// **PATH-S7: the route searches' scratch**: per thread, arrays indexed by node that the
/// bounded searches ([`RouteGraph::distances`], [`RouteGraph::path`],
/// [`RouteGraph::reaches`]) reuse in place of hash maps. A node's entries count only while
/// its stamp is the search's own, so a search clears nothing: it takes the next stamp.
pub(crate) mod search {
    use std::cell::RefCell;
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    #[derive(Default)]
    pub(crate) struct Scratch {
        stamp: u32,
        /// The stamp of the search that reached each node.
        pub seen: Vec<u32>,
        /// Each reached node's steps from the start.
        pub dist: Vec<u32>,
        /// Each reached node's parent (A* only).
        pub parent: Vec<u32>,
        /// The breadth-first search's visit list, in visit order.
        pub queue: Vec<u32>,
        /// The A*'s open list: (bound, steps, key, node).
        pub open: BinaryHeap<Reverse<(u32, u32, u64, usize)>>,
    }

    impl Scratch {
        /// A new search over `n` nodes: its stamp, the lists emptied.
        pub fn begin(&mut self, n: usize) -> u32 {
            if self.seen.len() < n {
                self.seen.resize(n, 0);
                self.dist.resize(n, 0);
                self.parent.resize(n, 0);
            }
            self.stamp = self.stamp.wrapping_add(1);
            if self.stamp == 0 {
                self.seen.fill(0);
                self.stamp = 1;
            }
            self.queue.clear();
            self.open.clear();
            self.stamp
        }
    }

    thread_local! {
        static SCRATCH: RefCell<Scratch> = RefCell::new(Scratch::default());
    }

    /// Run `f` on this thread's scratch (no search runs inside another).
    pub(crate) fn with<R>(f: impl FnOnce(&mut Scratch) -> R) -> R {
        SCRATCH.with_borrow_mut(f)
    }
}

/// Adjacency lists packed end to end (ROUTE-GRAPH): row `i` is `to[off[i]..off[i + 1]]`,
/// in the order its entries were pushed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Csr {
    off: Vec<usize>,
    to: Vec<usize>,
}

impl Csr {
    fn from_lists(lists: Vec<Vec<usize>>) -> Csr {
        let mut off = Vec::with_capacity(lists.len() + 1);
        let mut to = Vec::with_capacity(lists.iter().map(Vec::len).sum());
        off.push(0);
        for l in lists {
            to.extend(l);
            off.push(to.len());
        }
        Csr { off, to }
    }
}

impl std::ops::Index<usize> for Csr {
    type Output = [usize];
    fn index(&self, i: usize) -> &[usize] {
        &self.to[self.off[i]..self.off[i + 1]]
    }
}

/// A graph's node index by face. PATH-S2: the L0's column table
/// ([`crate::route_l0::Columns`], shared by every lineage's graph of one terrain and the
/// graphs derived from them) gives a face's flat id, and `remap` that id's node
/// (`u32::MAX`: none), in place of a hash map per lineage.
#[derive(Clone, Debug)]
struct NodeIndex {
    cols: std::sync::Arc<crate::route_l0::Columns>,
    remap: Vec<u32>,
}

impl NodeIndex {
    fn get(&self, site: &Site) -> Option<usize> {
        let g = self.cols.get(*site)?;
        self.remap.get(g as usize).copied().filter(|&i| i != u32::MAX).map(|i| i as usize)
    }

    /// PATH-S6: the nodes on column `(x, z)`'s faces (masked ones too), ascending in layer.
    fn column(&self, x: u32, z: u32) -> impl Iterator<Item = usize> + '_ {
        self.cols.column_ids(x, z).filter_map(move |g| self.remap.get(g as usize).copied().filter(|&i| i != u32::MAX).map(|i| i as usize))
    }

    /// The index of `faces` alone (any order; the monolithic build's).
    fn of_faces(width: u32, depth: u32, faces: &[Site]) -> NodeIndex {
        let cols = crate::route_l0::Columns::of_sites(width, depth, faces);
        let mut remap = vec![u32::MAX; cols.len()];
        for (i, f) in faces.iter().enumerate() {
            remap[cols.get(*f).expect("a listed face") as usize] = i as u32;
        }
        NodeIndex { cols: std::sync::Arc::new(cols), remap }
    }

    /// Bytes held by this index alone (its share of the column table aside).
    fn bytes(&self) -> usize {
        self.remap.capacity() * 4
    }
}

/// A graph's nodes and edges before its components ([`RouteGraph::from_raw`]): what
/// [`RouteGraph::build`] reads off the world, and what [`RouteTerrain`] keeps.
#[derive(Clone, Debug)]
struct RawGraph {
    faces: Vec<Site>,
    index: NodeIndex,
    adj: Csr,
    lines: Option<Csr>,
    climb: u32,
    width: u32,
    depth: u32,
    wrap_z: bool,
    voxel_m: f64,
}

impl RawGraph {
    /// **PATH-S2**: lineage `slot`'s nodes and edges read off the shared L0
    /// ([`crate::route_l0::SharedL0::export`]): nodes in key order, rows in the monolithic
    /// build's push order, the index the L0's column table.
    fn from_l0(view: &VoxelView<'_>, l0: &crate::route_l0::SharedL0, slot: usize) -> RawGraph {
        let c = view.config;
        let e = l0.export(slot);
        let adj = Csr { off: e.adj.0, to: e.adj.1 };
        let (lines, line_band) = match e.lines {
            Some(((off, to), band)) => (Some(Csr { off, to }), band),
            None => (None, Vec::new()),
        };
        if cfg!(debug_assertions) {
            debug_assert!(e.faces.windows(2).all(|p| site_key(p[0]) < site_key(p[1])), "nodes in key order");
            debug_assert_row_order(&e.faces, &adj, &e.adj_steps, c.wrap());
            if let Some(lines) = &lines {
                debug_assert_row_order(&e.faces, lines, &line_band, c.wrap());
            }
        }
        RawGraph {
            faces: e.faces,
            index: NodeIndex { cols: e.cols, remap: e.remap },
            adj,
            lines,
            climb: e.climb,
            width: c.width,
            depth: c.depth,
            wrap_z: c.topology.wraps_z(),
            voxel_m: c.voxel_m,
        }
    }

}

/// **ROUTE-GRAPH: a lineage's walking graph on the terrain alone**
/// ([`RouteTerrain::for_walking`]): [`RouteGraph::for_walking`]'s nodes and edges with no
/// face refused for its water, and the cell over each node the water stands in. The live
/// walking graph is this one less the nodes under water deeper than the adult wades
/// ([`RouteTerrain::wadeable`], [`RouteTerrain::graph`]), so it is rebuilt from the world
/// only when the terrain changes. PATH-S4: the live graph masks those nodes on this one's
/// nodes and edges, shared, and a change of wadeability flips their bits
/// ([`RouteGraph::rewet`]).
///
/// Exact: [`RouteGraph::for_walking`] refuses a face only for water deeper than the adult
/// wades (`standable_faces`); every other test (support, headroom, the disc's clearance, the
/// step edges, a climber's walls) reads the terrain alone. The one edge test that reads
/// water, the motor's own walk over a tight edge, walks only the two nodes' columns and
/// reads the water only on the face it stands on in each: its start node's, and in the next
/// column the face the step rule takes it to, which is its end node's or the walk ends on
/// another layer and the edge is refused either way. Between two wadeable nodes it reads no
/// water past its wade depth, so it judges the edge as the terrain does.
#[derive(Clone, Debug)]
pub struct RouteTerrain {
    /// PATH-S4: its nodes and edges, shared behind `Arc`s with every live graph derived from
    /// it ([`RouteTerrain::graph`], [`RouteGraph::rewet`]): a graph that masks none.
    shape: RouteGraph,
    /// The cell over each node (`Config::index`), whose free water is its depth's first.
    above: Vec<usize>,
    /// The adult's wade depth, metres.
    wade: f64,
    /// Each [`RouteWater`] face's node (`u32::MAX`: none), once bound to it
    /// ([`RouteTerrain::bind`]); PATH-EXPORT: [`UNSEEN`] until a read lists the face
    /// ([`RouteTerrain::resolve`]), so a bind costs no lookup per face.
    node_of: Vec<u32>,
}

/// PATH-EXPORT: a [`RouteWater`] face whose node a bound terrain graph has not looked up yet.
const UNSEEN: u32 = u32::MAX - 1;

/// **ROUTE-GRAPH: the water standing on the support faces**, read once a tick for every
/// lineage's walking graph ([`RouteTerrain::deep_nodes`]). Every node of every lineage's
/// terrain graph is a support face, so one read of the faces with free water over them serves
/// them all; a face with no free water in the cell over it has none standing on it.
#[derive(Clone, Debug)]
pub struct RouteWater {
    /// Every support face, column by column (`z · width + x`), each column's ascending in
    /// layer (PATH-S4: the wet set's column order), and the cell over each (`Config::index`).
    faces: Vec<Site>,
    cells: Vec<usize>,
    /// Column `c`'s faces are `col[c]..col[c + 1]`.
    col: Vec<u32>,
    /// The faces under water deeper than `over` at the last read, with that depth, metres.
    wet: Vec<(u32, f64)>,
    over: f64,
    /// The depth past which the last read stopped summing ([`RouteWater::read`]).
    cap: f64,
    /// PATH-S5: per route chunk ([`route_ver::chunk_at`]), the deepest water the last
    /// read found on any of its support faces, metres (summed only until past `cap`, as
    /// listed; 0 where none): what a pup's cached field checks its chunks against
    /// ([`crate::Fauna::pup_den_path`]).
    chunk_max: Vec<f64>,
    /// The route chunks across the map (`width` over [`crate::route_l0::CHUNK`], rounded up).
    chunks_x: usize,
}

impl RouteWater {
    /// Every support face of `view`'s terrain; no water read yet.
    pub fn new(view: &VoxelView<'_>) -> RouteWater {
        let c = view.config;
        let (mut faces, mut cells) = (Vec::new(), Vec::new());
        let mut col = Vec::with_capacity(c.width as usize * c.depth as usize + 1);
        col.push(0u32);
        for z in 0..c.depth {
            for x in 0..c.width {
                for y in view.supports_in_column(i64::from(x), z) {
                    faces.push(Site { x, y, z });
                    cells.push(c.index(i64::from(x), y + 1, z));
                }
                col.push(faces.len() as u32);
            }
        }
        let chunks_x = route_ver::chunks_across(c.width);
        let chunk_max = vec![0.0; route_ver::chunk_count(c.width, c.depth)];
        RouteWater { faces, cells, col, wet: Vec::new(), over: f64::INFINITY, cap: f64::INFINITY, chunk_max, chunks_x }
    }

    /// **PATH-EXPORT: this face list carried to `view`'s terrain**, the flips `cells` since
    /// (every cell whose solidity changed): [`RouteWater::new`]'s list, only the flipped
    /// columns re-read (a face's support reads its own column alone). No water read yet.
    /// `None` when it is another map's.
    pub(crate) fn spliced(&self, view: &VoxelView<'_>, cells: &[usize]) -> Option<RouteWater> {
        let c = view.config;
        let (w, plane) = (c.width as usize, c.width as usize * c.depth as usize);
        if self.col.len() != plane + 1 {
            return None;
        }
        let mut flipped: Vec<usize> = cells.iter().map(|&cell| {
            let (x, _, z) = c.coords(cell);
            z as usize * w + x as usize
        }).collect();
        flipped.sort_unstable();
        flipped.dedup();
        let (mut faces, mut cells_over) = (Vec::with_capacity(self.faces.len() + 64), Vec::with_capacity(self.faces.len() + 64));
        let mut col: Vec<u32> = Vec::with_capacity(plane + 1);
        col.push(0);
        let copy = |from: usize, to: usize, faces: &mut Vec<Site>, cells_over: &mut Vec<usize>, col: &mut Vec<u32>| {
            let (s0, s1) = (self.col[from] as usize, self.col[to] as usize);
            let base = faces.len() as u32;
            faces.extend_from_slice(&self.faces[s0..s1]);
            cells_over.extend_from_slice(&self.cells[s0..s1]);
            col.extend(self.col[from + 1..=to].iter().map(|&o| o - s0 as u32 + base));
        };
        let mut prev = 0;
        for &fc in &flipped {
            copy(prev, fc, &mut faces, &mut cells_over, &mut col);
            let (x, z) = ((fc % w) as u32, (fc / w) as u32);
            for y in view.supports_in_column(i64::from(x), z) {
                faces.push(Site { x, y, z });
                cells_over.push(c.index(i64::from(x), y + 1, z));
            }
            col.push(faces.len() as u32);
            prev = fc + 1;
        }
        copy(prev, plane, &mut faces, &mut cells_over, &mut col);
        let chunk_max = vec![0.0; self.chunk_max.len()];
        Some(RouteWater { faces, cells: cells_over, col, wet: Vec::new(), over: f64::INFINITY, cap: f64::INFINITY, chunk_max, chunks_x: self.chunks_x })
    }

    /// PATH-EXPORT's check: whether `other` lists the same faces, cells and columns.
    pub(crate) fn same_faces(&self, other: &RouteWater) -> bool {
        self.faces == other.faces && self.cells == other.cells && self.col == other.col
    }

    /// Read the water: every face under water deeper than `over` metres, with its depth
    /// (`VoxelView::water_depth_m`), in face order.
    ///
    /// **PATH-S4, event-driven**: read off the world's wet set
    /// ([`VoxelView::wet_over_solid`]'s masks, [`VoxelView::wet_solid_masks`]: the cells
    /// holding free water over a solid cell, a mask word per column), each naming the support
    /// face under it, instead of looking at the cell over every support face. PATH-S5: the
    /// face found by its rank among its column's support rows and its depth summed down the
    /// column's cells with the solid mask's stops, so no cell costs a search, a division or an
    /// index wrap (the S4 read was slower than the scan on big wet maps). A face with no free water in the cell over it has none
    /// standing on it, so the faces listed are the scan's. The faces that held water at the
    /// last read and hold none now are the ones the next diff of each lineage's deep nodes
    /// drops ([`RouteTerrain::deep_nodes`]). A view with no trusted wet set (a world loaded
    /// and not yet stepped) or no solid masks takes the scan
    /// ([`RouteWater::read_scan`]).
    ///
    /// A face's depth is summed only until it passes `cap` (the deepest finite wade of the
    /// lineages reading it; `f64::INFINITY`: in full): a depth listed past `cap` is a partial
    /// sum, which every wade depth up to `cap` judges as it judges the whole
    /// ([`RouteTerrain::deep_nodes`]).
    pub fn read(&mut self, view: &VoxelView<'_>, over: f64, cap: f64) {
        let Some((wet, solid)) = view.wet_solid_masks() else {
            self.read_scan(view, over);
            return;
        };
        let c = view.config;
        let (width, depth, height) = (c.width as usize, c.depth as usize, c.height);
        let plane = width * depth;
        debug_assert_eq!(self.col.len(), plane + 1, "a face list of this terrain");
        self.wet.clear();
        self.over = over;
        self.cap = cap;
        self.chunk_max.fill(0.0);
        let (free, voxel_m) = (view.free, c.voxel_m);
        // PATH-S5: the support faces of a column are the solid rows with a void row over them,
        // below the top row (`VoxelView::supports_in_column`), numbered in the face list in
        // ascending layer, so a face's number is its column's first plus the support rows
        // under it: no search, no division, no index wrap.
        let words = (height as usize).div_ceil(128);
        for (col, (wet_col, solid_col)) in wet.chunks_exact(words).zip(solid.chunks_exact(words)).enumerate() {
            if wet_col.iter().all(|&m| m == 0) { continue; }
            let (x, z) = (col % width, col / width);
            let k = (z >> route_ver::CHUNK_SHIFT) * self.chunks_x + (x >> route_ver::CHUNK_SHIFT);
            let mut first = self.col[col];
            for j in 0..words {
                let above = (solid_col[j] >> 1) | (solid_col.get(j + 1).copied().unwrap_or(0) << 127);
                let rows = height - j as u32 * 128;
                let below_top = if rows > 128 { u128::MAX } else { (1u128 << (rows - 1)) - 1 };
                let supports = solid_col[j] & !above & below_top;
                // Face bits, including water at row 128 above a face at row 127.
                let wet_above = (wet_col[j] >> 1) | (wet_col.get(j + 1).copied().unwrap_or(0) << 127);
                let mut m = supports & wet_above;
                while m != 0 {
                    let bit = m.trailing_zeros();
                    m &= m - 1;
                    let fy = j as u32 * 128 + bit;
                    let mut y = fy as usize + 1;
                    let mut sum = 0.0;
                    // The same cells and addition order as water_depth_m, stopping only
                    // after passing cap. Wet masks stop at solids and dry cells too.
                    while y < height as usize && (wet_col[y / 128] >> (y % 128)) & 1 != 0 {
                        let w = free[y * plane + col];
                        if !(w > 0.0) { break; }
                        sum += w;
                        if sum * voxel_m > cap { break; }
                        y += 1;
                    }
                    let d = sum * voxel_m;
                    if d > self.chunk_max[k] { self.chunk_max[k] = d; }
                    if d > over {
                        let u = first + (supports & ((1u128 << bit) - 1)).count_ones();
                        debug_assert_eq!(self.faces[u as usize], Site { x: x as u32, y: fy, z: z as u32 }, "the face's number");
                        self.wet.push((u, d));
                    }
                }
                first += supports.count_ones();
            }
        }
        debug_assert!(self.wet.windows(2).all(|p| p[0].0 < p[1].0), "faces in order");
    }

    /// [`RouteWater::read`] by the scan before PATH-S4: the cell over every support face
    /// looked at. The fallback, and the probe's before-cost.
    pub fn read_scan(&mut self, view: &VoxelView<'_>, over: f64) {
        self.wet.clear();
        self.over = over;
        self.cap = f64::INFINITY;
        self.chunk_max.fill(0.0);
        for (u, (&cell, f)) in self.cells.iter().zip(&self.faces).enumerate() {
            if view.free.get(cell).is_some_and(|&w| w > 0.0) {
                let d = view.water_depth_m(i64::from(f.x), f.y, f.z);
                let k = route_ver::chunk_at(self.chunks_x, f.x, f.z);
                if d > self.chunk_max[k] {
                    self.chunk_max[k] = d;
                }
                if d > over {
                    self.wet.push((u as u32, d));
                }
            }
        }
    }

    /// PATH-S5: the deepest water the last read found on a support face of route chunk `k`
    /// ([`route_ver::chunk_at`]), metres; 0 where it found none. Summed only until
    /// past [`RouteWater::cap`], so it bounds every face's depth only up to that.
    pub(crate) fn chunk_max(&self, k: usize) -> f64 {
        self.chunk_max[k]
    }

    /// The faces the last read listed, with their depths (in face order).
    #[doc(hidden)]
    pub fn wet_faces(&self) -> Vec<(Site, f64)> {
        self.wet.iter().map(|&(u, d)| (self.faces[u as usize], d)).collect()
    }

    /// The depth past which the last read listed a face.
    pub fn over(&self) -> f64 {
        self.over
    }

    /// The depth past which the last read stopped summing a face's water.
    pub fn cap(&self) -> f64 {
        self.cap
    }

    /// The faces the last read listed.
    pub fn wet_len(&self) -> usize {
        self.wet.len()
    }
}

impl RouteTerrain {
    /// The terrain graph of [`RouteGraph::for_walking`] with the same clearances.
    pub fn for_walking(
        view: &VoxelView<'_>,
        phys: &crate::FounderPhysiology,
        clearance_m: f64,
        line_clearance_m: f64,
    ) -> RouteTerrain {
        let raw = RouteGraph::raw(view, phys, clearance_m, line_clearance_m, f64::INFINITY);
        Self::of_raw(view, raw, phys.wade_depth_m(&phys.adult_body()))
    }

    /// **PATH-S2**: the terrain graphs of every lineage in `phys`, read off one shared L0
    /// built in one pass over the chunks (on the compute pool when `threads > 1`): each one
    /// [`RouteTerrain::for_walking`]'s, node for node and edge for edge. With the bytes the
    /// L0 held (the PATH-S2 memory readout).
    pub fn for_walking_all(
        view: &VoxelView<'_>,
        phys: &[&crate::FounderPhysiology],
        clearance_m: f64,
        line_clearance_m: f64,
        threads: usize,
    ) -> (Vec<RouteTerrain>, usize) {
        let v = view.config.voxel_m;
        let mut l0 = crate::route_l0::SharedL0::new(view);
        let lins: Vec<_> = phys.iter().map(|p| crate::route_l0::Lineage::of(p, v, clearance_m, line_clearance_m, f64::INFINITY)).collect();
        let slots = l0.annotate(view, &lins, threads);
        (slots.iter().zip(phys).map(|(&s, p)| Self::from_l0(view, &l0, s, p.wade_depth_m(&p.adult_body()))).collect(), l0.bytes())
    }

    /// Lineage `slot`'s terrain graph read off `l0` (annotated on the terrain alone), for an
    /// adult that wades `wade` metres.
    pub(crate) fn from_l0(view: &VoxelView<'_>, l0: &crate::route_l0::SharedL0, slot: usize, wade: f64) -> RouteTerrain {
        Self::of_raw(view, RawGraph::from_l0(view, l0, slot), wade)
    }

    fn of_raw(view: &VoxelView<'_>, raw: RawGraph, wade: f64) -> RouteTerrain {
        let c = view.config;
        let above = raw.faces.iter().map(|f| c.index(i64::from(f.x), f.y + 1, f.z)).collect();
        RouteTerrain { shape: RouteGraph::unlabelled(raw), above, wade, node_of: Vec::new() }
    }

    /// **PATH-S2's oracle**: [`RouteTerrain::for_walking`] by the monolithic build (the one
    /// before the shared L0), kept to check the L0 against. Not for the live path.
    #[doc(hidden)]
    pub fn oracle_for_walking(
        view: &VoxelView<'_>,
        phys: &crate::FounderPhysiology,
        clearance_m: f64,
        line_clearance_m: f64,
    ) -> RouteTerrain {
        let raw = RouteGraph::raw_monolithic(view, phys, clearance_m, line_clearance_m, f64::INFINITY);
        Self::of_raw(view, raw, phys.wade_depth_m(&phys.adult_body()))
    }

    /// The graph on every terrain node (none dropped for water): what the PATH-S2 check
    /// compares the L0's terrain graphs by.
    pub fn whole(&self) -> RouteGraph {
        self.graph(&vec![true; self.shape.faces.len()])
    }

    /// Bytes this terrain graph holds (its share of a shared column table aside): the
    /// PATH-S2 memory readout.
    pub fn bytes(&self) -> usize {
        self.shape.bytes() + self.above.capacity() * 8 + self.node_of.capacity() * 4
    }

    /// The adult's wade depth, metres.
    pub fn wade_m(&self) -> f64 {
        self.wade
    }

    /// Bind it to `water`'s faces, read off the same terrain: [`RouteTerrain::deep_nodes`]
    /// reads its nodes off `water`'s reads.
    ///
    /// PATH-EXPORT: each face's node is looked up when a read first lists the face
    /// ([`RouteTerrain::resolve`], or on the fly by [`RouteTerrain::deep_nodes`]), not here.
    pub fn bind(&mut self, water: &RouteWater) {
        self.node_of.clear();
        self.node_of.resize(water.faces.len(), UNSEEN);
    }

    /// PATH-EXPORT: the node of every face `water`'s last read listed deeper than the adult
    /// wades looked up and kept (bound, [`RouteTerrain::bind`]), so
    /// [`RouteTerrain::deep_nodes`] reads them off.
    pub fn resolve(&mut self, water: &RouteWater) {
        let wade = self.wade;
        for &(u, _) in water.wet.iter().filter(|&&(_, d)| d > wade) {
            let k = &mut self.node_of[u as usize];
            if *k == UNSEEN {
                *k = self.shape.face(water.faces[u as usize]).map_or(u32::MAX, |i| i as u32);
            }
        }
    }

    /// PATH-EXPORT: its terrain graph (every node, none masked).
    pub(crate) fn shape_graph(&self) -> &RouteGraph {
        &self.shape
    }

    /// **PATH-S5: what changed from terrain graph `old` to this one**, each with the nodes its
    /// live graph masks (`old_deep`, `deep`: sorted node lists), for the versioned caches
    /// ([`route_ver`]): into `dirty`, the route chunk of every node one has and the other lacks,
    /// and of every node both have whose row (as faces) or mask bit differs; returned, `None`
    /// when the two number the same faces the same, else each old node's node here
    /// (`u32::MAX`: gone). `Err` when the two cannot be compared (another map, or nodes out of
    /// key order): the caller starts fresh versions.
    pub(crate) fn changes_from(&self, old: &RouteTerrain, old_deep: &[u32], deep: &[u32], dirty: &mut Vec<usize>) -> Result<Option<Vec<u32>>, ()> {
        let (a, b) = (&old.shape, &self.shape);
        if !(a.sorted && b.sorted) || a.width != b.width || a.depth != b.depth || a.wrap_z != b.wrap_z {
            return Err(());
        }
        let across = route_ver::chunks_across(b.width);
        let chunk = |f: Site| route_ver::chunk_at(across, f.x, f.z);
        // Whether node `i` is in the sorted list `list`, walking `at` forward.
        let holds = |list: &[u32], at: &mut usize, i: usize| {
            while *at < list.len() && (list[*at] as usize) < i {
                *at += 1;
            }
            list.get(*at).is_some_and(|&k| k as usize == i)
        };
        let same_row = |i: usize, j: usize| {
            let (ra, rb) = (&a.adj[i], &b.adj[j]);
            ra.len() == rb.len() && ra.iter().zip(rb).all(|(&p, &q)| a.faces[p] == b.faces[q])
        };
        let mut map = vec![u32::MAX; a.faces.len()];
        let mut moved = a.faces.len() != b.faces.len();
        let (mut i, mut j, mut da, mut db) = (0, 0, 0, 0);
        while i < a.faces.len() || j < b.faces.len() {
            match (a.faces.get(i).map(|&f| site_key(f)), b.faces.get(j).map(|&f| site_key(f))) {
                (Some(x), Some(y)) if x == y => {
                    map[i] = j as u32;
                    moved |= i != j;
                    if holds(old_deep, &mut da, i) != holds(deep, &mut db, j) || !same_row(i, j) {
                        dirty.push(chunk(b.faces[j]));
                    }
                    i += 1;
                    j += 1;
                }
                (Some(x), Some(y)) if x < y => {
                    moved = true;
                    dirty.push(chunk(a.faces[i]));
                    i += 1;
                }
                (Some(_), None) => {
                    moved = true;
                    dirty.push(chunk(a.faces[i]));
                    i += 1;
                }
                (_, Some(_)) => {
                    moved = true;
                    dirty.push(chunk(b.faces[j]));
                    j += 1;
                }
                (None, None) => unreachable!(),
            }
        }
        Ok(moved.then_some(map))
    }

    /// Into `out`, in node order: the nodes under water deeper than the adult wades, as
    /// `water` (bound, [`RouteTerrain::bind`]) last read it — the nodes
    /// [`RouteTerrain::wadeable`] marks `false`. `water` must have read past no more than
    /// the wade depth, and the wade depth be at least 0 (a dry face is then wadeable).
    pub fn deep_nodes(&self, water: &RouteWater, out: &mut Vec<u32>) {
        out.clear();
        assert!(water.over <= self.wade && self.wade >= 0.0, "the water read covers this wade depth");
        assert!(self.wade <= water.cap || self.wade == f64::INFINITY, "the water read summed past this wade depth");
        if self.wade == f64::INFINITY {
            return;
        }
        let node = |u: u32| match self.node_of[u as usize] {
            UNSEEN => self.shape.face(water.faces[u as usize]).map_or(u32::MAX, |i| i as u32),
            k => k,
        };
        out.extend(water.wet.iter().filter(|&&(_, d)| d > self.wade).map(|&(u, _)| node(u)).filter(|&k| k != u32::MAX));
        out.sort_unstable();
    }

    /// The node count, wadeable or not.
    pub fn len(&self) -> usize {
        self.shape.faces.len()
    }

    /// Whether it has no nodes.
    pub fn is_empty(&self) -> bool {
        self.shape.faces.is_empty()
    }

    /// Into `out`, per node: whether the adult wades the water on it now (`standable_faces`'
    /// test, `water_depth_m` no deeper than its wade depth). A dry node reads one cell: a
    /// support face's cell over it is void, so with no free water there its depth is 0.
    pub fn wadeable(&self, view: &VoxelView<'_>, out: &mut Vec<bool>) {
        out.clear();
        let wade = self.wade;
        let dry = !(0.0 > wade);
        if wade == f64::INFINITY {
            out.resize(self.shape.faces.len(), true);
            return;
        }
        out.extend(self.shape.faces.iter().zip(&self.above).map(|(f, &i)| {
            if view.free.get(i).is_some_and(|&w| w > 0.0) {
                !(view.water_depth_m(i64::from(f.x), f.y, f.z) > wade)
            } else {
                dry
            }
        }));
    }

    /// **The walking graph on the nodes `keep` marks** ([`RouteTerrain::wadeable`]): the
    /// terrain graph with the others masked (PATH-S4), its components labelled in one pass.
    /// Node for node, edge for edge and in the same order what [`RouteGraph::for_walking`]
    /// builds from the world with the water that marked them ([`RouteGraph::differs_from`]),
    /// under the terrain's node numbers. A change of marks after it is [`RouteGraph::rewet`].
    pub fn graph(&self, keep: &[bool]) -> RouteGraph {
        assert_eq!(keep.len(), self.shape.faces.len(), "one mark per terrain node");
        let mut g = self.shape.clone();
        g.wet = route_wet::mask_of(keep);
        let (components, live) = route_wet::label_on(&g.faces, &g.adj, g.wet.as_ref(), g.route_wrap());
        g.components = components;
        g.live = live;
        g
    }

    /// **PATH-S4's oracle and before-cost**: the graph on the nodes `keep` marks as the
    /// derivation before PATH-S4 made it — a compact graph of those nodes alone, its rows
    /// remapped and its components walked whole. Not for the live path.
    #[doc(hidden)]
    pub fn oracle_graph(&self, keep: &[bool]) -> RouteGraph {
        let raw = &self.shape;
        let n = raw.faces.len();
        assert_eq!(keep.len(), n, "one mark per terrain node");
        let mut remap = vec![u32::MAX; n];
        let mut faces = Vec::with_capacity(n);
        for k in 0..n {
            if keep[k] {
                remap[k] = faces.len() as u32;
                faces.push(raw.faces[k]);
            }
        }
        let pick = |rows: &Csr| -> Csr {
            let mut off = Vec::with_capacity(faces.len() + 1);
            let mut to = Vec::with_capacity(rows.to.len());
            off.push(0);
            for k in (0..n).filter(|&k| keep[k]) {
                to.extend(rows[k].iter().map(|&j| remap[j]).filter(|&j| j != u32::MAX).map(|j| j as usize));
                off.push(to.len());
            }
            Csr { off, to }
        };
        let adj = pick(&raw.adj);
        let lines = raw.lines.as_deref().map(pick);
        // Each face's terrain node, then that node's node here.
        let by_face = raw.index.remap.iter().map(|&t| if t == u32::MAX { u32::MAX } else { remap[t as usize] }).collect();
        let index = NodeIndex { cols: raw.index.cols.clone(), remap: by_face };
        RouteGraph::from_raw(RawGraph { faces, index, adj, lines, climb: raw.climb, width: raw.width, depth: raw.depth, wrap_z: raw.wrap_z, voxel_m: raw.voxel_m })
    }
}

impl RouteGraph {
    /// The route graph of a founder lineage's adult body, its disc grown by `margin_m`
    /// ([`crate::FoundingConfig::clearance_margin_m`], as the founding's): the founding's
    /// and the habitat verdict's graph, nodes, edges and lines alike on the grown disc.
    pub fn for_founder(view: &VoxelView<'_>, phys: &crate::FounderPhysiology, margin_m: f64) -> RouteGraph {
        Self::build(view, phys, margin_m, margin_m)
    }

    /// **ROUTE-WALK, the walking graph** the live animals route on (pack routes, the patrol,
    /// hunting; [`crate::FaunaConfig::route_clearance_m`],
    /// [`crate::FaunaConfig::route_line_clearance_m`]): nodes and edges where the adult's
    /// disc grown by `clearance_m` stands and steps clear, as [`RouteGraph::for_founder`]
    /// judges them; straight lines ([`RouteGraph::walk_line`]) only over the nodes and
    /// edges where the disc grown by `line_clearance_m` does too. The graph on the
    /// founding's margin left out ground the motor walks: in seed 9 of the Veilhound clone
    /// world a strip a voxel deep between the depth edge and a wall, 2.5 cm wider than the
    /// adult's disc and walked both ways, had no node, cutting the den off from the basin
    /// its hounds rested in.
    pub fn for_walking(
        view: &VoxelView<'_>,
        phys: &crate::FounderPhysiology,
        clearance_m: f64,
        line_clearance_m: f64,
    ) -> RouteGraph {
        Self::build(view, phys, clearance_m, line_clearance_m)
    }

    fn build(view: &VoxelView<'_>, phys: &crate::FounderPhysiology, margin_m: f64, line_margin_m: f64) -> RouteGraph {
        let wade = phys.wade_depth_m(&phys.adult_body());
        Self::from_raw(Self::raw(view, phys, margin_m, line_margin_m, wade))
    }

    /// **PATH-S2's oracle**: [`RouteGraph::for_founder`] by the monolithic build.
    #[doc(hidden)]
    pub fn oracle_for_founder(view: &VoxelView<'_>, phys: &crate::FounderPhysiology, margin_m: f64) -> RouteGraph {
        let wade = phys.wade_depth_m(&phys.adult_body());
        Self::from_raw(Self::raw_monolithic(view, phys, margin_m, margin_m, wade))
    }

    /// **PATH-S2's oracle**: [`RouteGraph::for_walking`] by the monolithic build.
    #[doc(hidden)]
    pub fn oracle_for_walking(view: &VoxelView<'_>, phys: &crate::FounderPhysiology, clearance_m: f64, line_clearance_m: f64) -> RouteGraph {
        let wade = phys.wade_depth_m(&phys.adult_body());
        Self::from_raw(Self::raw_monolithic(view, phys, clearance_m, line_clearance_m, wade))
    }

    /// The nodes and edges [`RouteGraph::build`] reads off the world for a body that wades
    /// `wade` metres (`f64::INFINITY`: the terrain alone, [`RouteTerrain`]). PATH-S2: read off
    /// a shared L0 ([`crate::route_l0::SharedL0`]) annotated for this one lineage; the same
    /// graph as [`RouteGraph::raw_monolithic`] builds.
    fn raw(view: &VoxelView<'_>, phys: &crate::FounderPhysiology, margin_m: f64, line_margin_m: f64, wade: f64) -> RawGraph {
        let mut l0 = crate::route_l0::SharedL0::new(view);
        let lin = crate::route_l0::Lineage::of(phys, view.config.voxel_m, margin_m, line_margin_m, wade);
        let slot = l0.annotate(view, &[lin], cubarium_voxel::default_threads())[0];
        RawGraph::from_l0(view, &l0, slot)
    }

    /// **The monolithic build** (before PATH-S2): one lineage's nodes and edges straight off
    /// the world, kept as the oracle the L0 is checked against.
    fn raw_monolithic(view: &VoxelView<'_>, phys: &crate::FounderPhysiology, margin_m: f64, line_margin_m: f64, wade: f64) -> RawGraph {
        let c = view.config;
        let v = c.voxel_m;
        let body = phys.adult_body();
        let step = phys.step_limits(v);
        let room = body.headroom_voxels(v);
        let margin_m = margin_m.max(0.0);
        let r = body.footprint_radius() + margin_m;
        let clear = |x: f64, z: f64, y: u32| crate::body::pose_clear(view, x, z, y, r, room, step);
        // The lines' disc, when wider than the nodes' (else the lines are every edge).
        let r_line = (line_margin_m > margin_m).then(|| body.footprint_radius() + line_margin_m);
        let clear_line = |x: f64, z: f64, y: u32| r_line.is_none_or(|rl| crate::body::pose_clear(view, x, z, y, rl, room, step));
        let faces: Vec<Site> = standable_faces(view, &body, wade)
            .into_iter()
            .filter(|f| {
                let z = (f64::from(f.z) + 0.5) * v;
                c.topology.wraps_z() || (z + 1e-9 >= body.footprint_radius() && z <= f64::from(c.depth) * v - body.footprint_radius() + 1e-9)
            })
            .filter(|f| clear((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v, f.y))
            .collect();
        // PATH-S0: the nodes are numbered in key order (`standable_faces`' loop order).
        debug_assert!(faces.windows(2).all(|p| site_key(p[0]) < site_key(p[1])), "nodes in key order");
        let index: FxHashMap<Site, usize> = faces.iter().enumerate().map(|(i, f)| (*f, i)).collect();
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); faces.len()];
        let wide: Vec<bool> = match r_line {
            Some(_) => faces.iter().map(|f| clear_line((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v, f.y)).collect(),
            None => Vec::new(),
        };
        let mut lines: Option<Vec<Vec<usize>>> = r_line.map(|_| vec![Vec::new(); faces.len()]);
        let climb = step.mutual();
        for (i, f) in faces.iter().enumerate() {
            for (dx, dz) in [(1i64, 0i64), (0, 1)] {
                let nz = i64::from(f.z) + dz;
                let Some(nz) = c.wrap().z(nz) else { continue };
                let nx = (i64::from(f.x) + dx).rem_euclid(i64::from(c.width)) as u32;
                let (mx, mz) = ((f64::from(f.x) + 0.5 + dx as f64 / 2.0) * v, (f64::from(f.z) + 0.5 + dz as f64 / 2.0) * v);
                for ny in f.y.saturating_sub(climb)..=f.y + climb {
                    let Some(&j) = index.get(&Site { x: nx, y: ny, z: nz as u32 }) else {
                        continue;
                    };
                    if !(clear(mx, mz, f.y) && clear(mx, mz, ny)) {
                        continue;
                    }
                    let line_clear = lines.is_none() || (wide[i] && wide[j] && clear_line(mx, mz, f.y) && clear_line(mx, mz, ny));
                    if !line_clear || (ny != f.y && step.up != step.down) {
                        let a = ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
                        let b = (a.0 + dx as f64 * v, a.1 + dz as f64 * v);
                        let walks = |from, to, y0, y1| {
                            crate::body::motor_walk(view, from, to, y0, r, wade, room, step) == Some(y1)
                        };
                        if !(walks(a, b, f.y, ny) && walks(b, a, ny, f.y)) {
                            continue;
                        }
                    }
                    if line_clear && let Some(lines) = lines.as_mut() {
                        lines[i].push(j);
                        lines[j].push(i);
                    }
                    adj[i].push(j);
                    adj[j].push(i);
                }
            }
        }
        // PATH-S0, row order (§8.2): where each row's climb entries start, for the check below.
        let step_band: Vec<usize> = if cfg!(debug_assertions) { adj.iter().map(Vec::len).collect() } else { Vec::new() };
        let line_band: Vec<usize> =
            if cfg!(debug_assertions) { lines.as_ref().map_or_else(Vec::new, |l| l.iter().map(Vec::len).collect()) } else { Vec::new() };
        if phys.climbs_walls {
            for (i, f) in faces.iter().enumerate() {
                for dir in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                    let crate::Face::Climb(top) = crate::wall_ascent(view, i64::from(f.x), f.y, f.z, dir, room, step.up)
                    else {
                        continue;
                    };
                    let to = Site {
                        x: (i64::from(f.x) + dir.0).rem_euclid(i64::from(c.width)) as u32,
                        y: top,
                        z: (i64::from(f.z) + dir.1) as u32,
                    };
                    if let Some(&j) = index.get(&to) {
                        adj[i].push(j);
                        adj[j].push(i);
                        if let Some(lines) = lines.as_mut() {
                            if wide[i] && wide[j] {
                                lines[i].push(j);
                                lines[j].push(i);
                            }
                        }
                    }
                }
            }
        }
        let adj = Csr::from_lists(adj);
        let lines = lines.map(Csr::from_lists);
        if cfg!(debug_assertions) {
            debug_assert_row_order(&faces, &adj, &step_band, c.wrap());
            if let Some(lines) = &lines {
                debug_assert_row_order(&faces, lines, &line_band, c.wrap());
            }
        }
        RawGraph { index: NodeIndex::of_faces(c.width, c.depth, &faces), faces, adj, lines, climb, width: c.width, depth: c.depth, wrap_z: c.topology.wraps_z(), voxel_m: v }
    }

    /// The graph on `raw`'s nodes and edges: its index, and its components with their sizes
    /// and extents.
    ///
    /// PATH-S0: canonical whatever order the nodes come in. A component's id is its lowest
    /// face's key ([`ComponentId`]), its x extent the minimal arc covering its columns
    /// ([`covering_arc`]), neither depending on the walk's order. The arc is read off the
    /// walk all the same: every edge joins neighbouring columns, so x unwrapped along the
    /// walk takes every value between its least and greatest, `L` apart; under the whole ring
    /// those values are the occupied columns, one arc of `L`, and from the whole ring on every
    /// column is occupied, an arc of `width - 1`. So the arc is `min(L, width - 1)` whichever
    /// node the walk starts from. Before PATH-S0 the id was the first node's index and x was
    /// `L`: the same values for every component under half the ring, the nodes being in key
    /// order.
    fn from_raw(raw: RawGraph) -> RouteGraph {
        let mut g = Self::unlabelled(raw);
        let (components, live) = route_wet::label_on(&g.faces, &g.adj, None, g.route_wrap());
        g.components = components;
        g.live = live;
        g
    }

    /// `raw`'s nodes and edges behind `Arc`s, nothing masked and no component labelled yet
    /// (PATH-S4: [`RouteTerrain`]'s shape, which its live graphs share).
    fn unlabelled(raw: RawGraph) -> RouteGraph {
        let sorted = raw.faces.windows(2).all(|p| site_key(p[0]) < site_key(p[1]));
        Self::unlabelled_sorted(raw, sorted)
    }

    /// [`RouteGraph::unlabelled`], whether its nodes ascend in key order known (PATH-EXPORT:
    /// a splice keeps them in order).
    fn unlabelled_sorted(raw: RawGraph, sorted: bool) -> RouteGraph {
        let RawGraph { faces, index, adj, lines, climb, width, depth, wrap_z, voxel_m } = raw;
        debug_assert_eq!(sorted, faces.windows(2).all(|p| site_key(p[0]) < site_key(p[1])), "the nodes' order as given");
        let live = faces.len();
        let components = route_wet::label_on(&[], &Csr { off: vec![0], to: Vec::new() }, None, cubarium_voxel::Wrap { width, depth, wrap_z }).0;
        RouteGraph {
            faces: faces.into(),
            components,
            index: Arc::new(index),
            adj: Arc::new(adj),
            lines: lines.map(Arc::new),
            wet: None,
            live,
            sorted,
            climb,
            width,
            depth,
            wrap_z,
            voxel_m,
            stamp: None,
        }
    }

    /// **ROUTE-WALK, a diagnostic**: for each support face in column `(x, z)` (layers
    /// `ys`), which of [`RouteGraph::for_founder`]'s tests it passes: standable (support,
    /// wade, headroom), inside the depth edges, the disc of radius + `margin_m` clear at its
    /// centre, the bare disc clear at its centre, and the deepest any solid reaches into each
    /// disc there (metres). Read only.
    pub fn face_tests(
        view: &VoxelView<'_>,
        phys: &crate::FounderPhysiology,
        margin_m: f64,
        x: u32,
        z: u32,
        ys: std::ops::RangeInclusive<u32>,
    ) -> Vec<String> {
        let c = view.config;
        let v = c.voxel_m;
        let body = phys.adult_body();
        let step = phys.step_limits(v);
        let room = body.headroom_voxels(v);
        let r0 = body.footprint_radius();
        let r = r0 + margin_m.max(0.0);
        let (cx, cz) = ((f64::from(x) + 0.5) * v, (f64::from(z) + 0.5) * v);
        let mut out = Vec::new();
        for y in ys {
            if !view.is_support(i64::from(x), y, z) {
                continue;
            }
            let wade = view.water_depth_m(i64::from(x), y, z) <= phys.wade_depth_m(&body);
            let head = has_headroom(view, i64::from(x), y, z, room);
            let edge = c.topology.wraps_z() || (cz + 1e-9 >= r0 && cz <= f64::from(c.depth) * v - r0 + 1e-9);
            let clear_m = crate::body::pose_clear(view, cx, cz, y, r, room, step);
            let clear_0 = crate::body::pose_clear(view, cx, cz, y, r0, room, step);
            let pen_m = crate::body::pose_penetration(view, cx, cz, y, r, room, step);
            let pen_0 = crate::body::pose_penetration(view, cx, cz, y, r0, room, step);
            out.push(format!(
                "({x},{y},{z}) wade={wade} headroom={head} edge={edge} clear_r+m={clear_m} clear_r={clear_0} pen_r+m={pen_m:.4} pen_r={pen_0:.4} r={r0:.4} m={margin_m:.3} v={v}"
            ));
        }
        out
    }

    /// ROUTE-GRAPH's check: where this graph differs from `other` — nodes (in order), the node
    /// index, edges and line edges (row by row, in order), components with their sizes and
    /// extents — or `None` when they are the same graph. PATH-S0: it compares the canonical
    /// form, component ids being face keys ([`ComponentId`]) and x extents covering arcs.
    pub fn differs_from(&self, other: &RouteGraph) -> Option<String> {
        // PATH-S4: the graphs on their nodes (masked nodes aside), compared through the
        // nodes' order, so a masked terrain graph and a compact build compare as the same
        // graph when they hold the same nodes and edges.
        let (a, b): (Vec<usize>, Vec<usize>) = (self.nodes().collect(), other.nodes().collect());
        if a.len() != b.len() || a.iter().zip(&b).any(|(&i, &j)| self.faces[i] != other.faces[j]) {
            let only: Vec<&Site> = a.iter().map(|&i| &self.faces[i]).filter(|f| other.face(**f).is_none()).take(4).collect();
            let gone: Vec<&Site> = b.iter().map(|&j| &other.faces[j]).filter(|f| self.face(**f).is_none()).take(4).collect();
            return Some(format!("nodes {} vs {}: only here {only:?}, only there {gone:?}", a.len(), b.len()));
        }
        let lookup = |g: &RouteGraph, nodes: &[usize]| {
            nodes.iter().all(|&i| g.face(g.faces[i]) == Some(i))
                && g.index.remap.iter().filter(|&&i| i != u32::MAX && g.is_node(i as usize)).count() == nodes.len()
        };
        if !lookup(self, &a) || !lookup(other, &b) {
            return Some("node index".into());
        }
        let rows_differ = |p: &Csr, q: &Csr, i: usize, j: usize| {
            let x = p[i].iter().filter(|&&k| self.is_node(k)).map(|&k| self.faces[k]);
            let y = q[j].iter().filter(|&&k| other.is_node(k)).map(|&k| other.faces[k]);
            !x.eq(y)
        };
        if let Some(k) = (0..a.len()).find(|&k| rows_differ(&self.adj, &other.adj, a[k], b[k])) {
            let (i, j) = (a[k], b[k]);
            let mine: Vec<Site> = self.row(i).map(|n| self.faces[n]).collect();
            let theirs: Vec<Site> = other.row(j).map(|n| other.faces[n]).collect();
            return Some(format!("edges of node {k} {:?}: {mine:?} vs {theirs:?}", self.faces[i]));
        }
        match (&self.lines, &other.lines) {
            (None, None) => {}
            (Some(p), Some(q)) => {
                if (0..a.len()).any(|k| rows_differ(p, q, a[k], b[k])) {
                    return Some("line edges".into());
                }
            }
            _ => return Some("line edges".into()),
        }
        if a.iter().zip(&b).any(|(&i, &j)| self.components[i] != other.components[j]) {
            return Some("components".into());
        }
        let (p, q) = (self.components.table(self.width), other.components.table(other.width));
        if p.iter().any(|(k, v)| q.get(k).is_none_or(|w| w.0 != v.0)) || p.len() != q.len() {
            return Some("component sizes".into());
        }
        if p.iter().any(|(k, v)| q.get(k).is_none_or(|w| w.1 != v.1)) {
            return Some("component extents".into());
        }
        if (self.climb, self.width, self.depth) != (other.climb, other.width, other.depth) || self.voxel_m.to_bits() != other.voxel_m.to_bits() {
            return Some("dimensions".into());
        }
        None
    }

    /// Each component's node count, by id (the readout and the checks).
    pub fn sizes(&self) -> FxHashMap<ComponentId, usize> {
        self.components.table(self.width).into_iter().map(|(k, (n, _))| (k, n)).collect()
    }

    /// Each component's extent, by id ([`RouteGraph::island`]'s reading).
    pub fn extents(&self) -> FxHashMap<ComponentId, (u32, u32)> {
        self.components.table(self.width).into_iter().map(|(k, (_, e))| (k, e)).collect()
    }

    /// Whether `other` is built on the same terrain graph: the same faces and rows, masks
    /// aside (PATH-S4: its node numbers mean the same nodes). Each graph's index answers for
    /// its own faces, so two indexes over different column tables still agree.
    pub fn same_shape(&self, other: &RouteGraph) -> bool {
        let same = |p: &Csr, q: &Csr| p == q;
        (Arc::ptr_eq(&self.faces, &other.faces) || self.faces == other.faces)
            && (Arc::ptr_eq(&self.adj, &other.adj) || same(&self.adj, &other.adj))
            && match (&self.lines, &other.lines) {
                (None, None) => true,
                (Some(p), Some(q)) => Arc::ptr_eq(p, q) || same(p, q),
                _ => false,
            }
    }

    /// Bytes this graph holds, its share of a shared column table aside (the PATH-S2
    /// memory readout): nodes, index, rows, mask and components. PATH-S4: a live graph shares
    /// all but its mask and components with its terrain graph.
    pub fn bytes(&self) -> usize {
        let csr = |r: &Csr| (r.off.capacity() + r.to.capacity()) * std::mem::size_of::<usize>();
        self.faces.len() * std::mem::size_of::<Site>()
            + self.index.bytes()
            + csr(&self.adj)
            + self.lines.as_deref().map_or(0, csr)
            + self.wet.as_ref().map_or(0, |w| w.bytes())
            + self.components.bytes()
    }

    /// PATH-S4: the bytes a live graph holds beyond its terrain graph's: its mask and its
    /// components.
    pub fn own_bytes(&self) -> usize {
        self.wet.as_ref().map_or(0, |w| w.bytes()) + self.components.bytes()
    }

    /// The bytes of the shared column table its index reads (once per terrain, whatever
    /// the number of graphs on it).
    pub fn columns_bytes(&self) -> usize {
        self.index.cols.bytes()
    }

    /// The node count of node `i`'s walkable component (WADE-OUT's pocket test).
    pub fn component_len(&self, i: usize) -> usize {
        if i < self.components.len() { self.components.size_of(i) } else { 0 }
    }

    /// The node on `site`, if the disc stands clear there (and its water does not mask it).
    pub fn face(&self, site: Site) -> Option<usize> {
        self.index.get(&site).filter(|&i| self.is_node(i))
    }

    /// The walkable component of the node on `site`.
    pub fn component_of(&self, site: Site) -> Option<ComponentId> {
        self.face(site).map(|i| self.components[i])
    }

    /// **PATH-S6: the nodes on the columns within `r` of column `(x, z)`** (a square, x
    /// wrapping round the ring, z clipped to the map; each column once, the whole ring when
    /// the square spans it), column by column, each column's nodes ascending in layer. Reads
    /// only those columns (the graph's column table), not every face.
    pub fn nodes_in_square(&self, x: i64, z: i64, r: u32) -> std::vec::IntoIter<usize> {
        let mut out = Vec::new();
        self.nodes_in_rows(x, z, i64::from(r), |_| i64::from(r), &mut out);
        out.into_iter()
    }

    /// **PATH-S6: the nodes whose centre may lie within `radius_m` of the point `(x, z)`**
    /// (metres, x round the ring), read off only the columns about the point's column that
    /// could hold one, row by row; a caller filters by the exact distance. A column `o`
    /// columns across and `p` along from the point's has every point of it at least
    /// `|o| - 1/2` and `|p| - 1/2` columns from its centre wherever the point lies in its own
    /// column, so with `R = radius_m / voxel` the rows `max(|p| - 1, 0) ≤ R` and in each
    /// the columns `|o| ≤ ⌊√(R² - max(|p| - 1, 0)²)⌋ + 1` hold every such node (half a
    /// column to spare for rounding). None for a radius below 0 or not a number (no
    /// distance passes it); every node for one past the map.
    pub fn nodes_around(&self, (x, z): (f64, f64), radius_m: f64) -> std::vec::IntoIter<usize> {
        let mut out = Vec::new();
        let v = self.voxel_m;
        let all = i64::from(self.width) + i64::from(self.depth);
        if radius_m >= 0.0 {
            let r = if v > 0.0 { radius_m / v } else { f64::INFINITY };
            let col = |m: f64| if v > 0.0 { (m / v).floor() as i64 } else { 0 };
            if r >= all as f64 {
                self.nodes_in_rows(0, 0, all, |_| all, &mut out);
            } else {
                let span = |p: i64| {
                    let m = (p.abs() - 1).max(0) as f64;
                    if m > r { -1 } else { (r * r - m * m).sqrt().floor() as i64 + 1 }
                };
                let (cx, cz, rows) = (col(x), col(z), r.floor() as i64 + 1);
                // A column costs about two faces of a scan: past that, scan the nodes.
                let w = i64::from(self.width);
                let zs = self.route_wrap().z_interval(cz.saturating_sub(rows), cz.saturating_add(rows)).unwrap_or(cubarium_voxel::Span { start: 0, len: 0, n: self.depth, wraps: false });
                let cols: i64 = zs.iter().map(|z| span(self.route_wrap().dz(cz, i64::from(z)))).filter(|&s| s >= 0).map(|s| s.saturating_mul(2).saturating_add(1).min(w)).sum();
                if cols.saturating_mul(2) >= self.faces.len() as i64 {
                    out.extend(self.nodes());
                } else {
                    self.nodes_in_rows(cx, cz, rows, span, &mut out);
                }
            }
        }
        out.into_iter()
    }

    /// The nodes on rows `z - r ..= z + r` (clipped to the map), on each row `p` from `z`
    /// the columns within `span(p)` of `x` round the ring (each once; none for a negative
    /// span), pushed onto `out` column by column.
    fn nodes_in_rows(&self, x: i64, z: i64, r: i64, span: impl Fn(i64) -> i64, out: &mut Vec<usize>) {
        let w = i64::from(self.width);
        let Some(zs) = self.route_wrap().z_interval(z.saturating_sub(r), z.saturating_add(r)) else { return };
        for cz in zs.iter() {
            let cz = i64::from(cz);
            let s = span(self.route_wrap().dz(z, cz));
            if s < 0 {
                continue;
            }
            let (x0, x1) = if s.saturating_mul(2).saturating_add(1) >= w { (0, w - 1) } else { (x.saturating_sub(s), x.saturating_add(s)) };
            for cx in x0..=x1 {
                out.extend(self.index.column(cx.rem_euclid(w) as u32, cz as u32).filter(|&i| self.is_node(i)));
            }
        }
    }

    /// The node nearest `(x, z)` within `radius` columns of `site`'s column, within the
    /// step of its layer: where a body standing (or a prey caught) at `site` is on the
    /// graph when the disc does not stand clear on its own face.
    pub fn node_near(&self, site: Site, xz: (f64, f64), radius: u32) -> Option<usize> {
        self.node_near_where(site, xz, radius, |_| true)
    }

    /// The side, in columns, of the square an island fits in ([`RouteGraph::island`]) for a
    /// body whose disc reaches `own_cols` columns from its centre: its footprint, and its own
    /// width of walking to either side of it (`4 · own_cols + 1`, at least 5). A component
    /// that small takes the body nowhere: a shelf a voxel deep and a few long on a terraced
    /// slope, or a lone clear spot.
    pub fn island_side(own_cols: u32) -> u32 {
        4 * own_cols.max(1) + 1
    }

    /// **ISLAND** (SP-STUCK): whether node `i`'s whole walkable component fits in a square
    /// `side` columns on a side. On a steep terraced vine slope the seedporter's graph held
    /// hundreds of components of one to four nodes (shelves a voxel deep); a body on one
    /// counted as on its graph ([`RouteGraph::node_near`]), so neither DROP nor a reflex walk
    /// found it stranded, and seedporters stood on such shelves for hours, starving (branch
    /// s3, 2026-10-11). Exact: the walk over the component stops at the first node that widens
    /// it past `side`.
    ///
    /// LS-SLOW: read from the component's extent, measured once when the graph is built. The
    /// walk ran per call, and a body off its graph on a high mesa of 858 nodes, its component
    /// narrower than the adult loftstrider's square (37 columns), had it run over the whole
    /// mesa for every candidate node of every face its way back on searched: 3.5 s a search.
    /// A component that fits in `side` columns lies in one arc of the ring under half of it,
    /// so read from any of its nodes it measures the same; a square of half the ring or more
    /// takes the walk ([`RouteGraph::island_walk`]).
    pub fn island(&self, i: usize, side: u32) -> bool {
        if u64::from(side) * 2 > u64::from(self.width) {
            return self.island_walk(i, side);
        }
        let Some((ex, ez)) = (i < self.components.len()).then(|| self.components.extent_of(i, self.width)).flatten() else { return false };
        ex < side && ez < side
    }

    /// [`RouteGraph::island`] by the walk over node `i`'s component from `i`, x wrapped about
    /// it, stopping at the first node that widens it past `side`.
    pub fn island_walk(&self, i: usize, side: u32) -> bool {
        let Some(&origin) = self.faces.get(i).filter(|_| self.is_node(i)) else { return false };
        let w = i64::from(self.width);
        let side = i64::from(side);
        let (mut x0, mut x1, mut z0, mut z1) = (0i64, 0i64, 0i64, 0i64);
        let mut seen = rustc_hash::FxHashSet::default();
        seen.insert(i);
        let mut stack = vec![i];
        while let Some(j) = stack.pop() {
            let f = self.faces[j];
            let dx = (i64::from(f.x) - i64::from(origin.x)).rem_euclid(w);
            let dx = if dx > w / 2 { dx - w } else { dx };
            let dz = self.route_wrap().dz(i64::from(origin.z), i64::from(f.z));
            (x0, x1, z0, z1) = (x0.min(dx), x1.max(dx), z0.min(dz), z1.max(dz));
            if x1 - x0 >= side || z1 - z0 >= side {
                return false;
            }
            for k in self.row(j) {
                if seen.insert(k) {
                    stack.push(k);
                }
            }
        }
        true
    }

    /// **The node a body is on** (SP-STUCK), for a body of radius `r` standing on `site` with
    /// its centre at `xz`: `site`'s own node, else the nearest node within `radius` columns
    /// and the step ([`RouteGraph::node_near`]) to whose centre the walker's motor walks from
    /// `xz` ([`crate::body::motor_walk`]) — never a node on an island
    /// ([`RouteGraph::island`], [`RouteGraph::island_side`] of `radius`). The plain
    /// [`RouteGraph::node_near`] counted a body on a shelf as on its graph by the node on
    /// the next shelf up, a step its motor refuses from where it stands, or by its shelf's
    /// own component of a node or two: it was on no graph it could walk.
    #[allow(clippy::too_many_arguments)]
    pub fn node_under(
        &self,
        view: &VoxelView<'_>,
        site: Site,
        xz: (f64, f64),
        r: f64,
        headroom: u32,
        step: crate::StepLimits,
        wade_m: f64,
        radius: u32,
    ) -> Option<usize> {
        let side = Self::island_side(radius);
        let ring = self.route_wrap().metres(self.voxel_m);
        self.node_near_where(site, xz, radius, |f| {
            let Some(j) = self.face(f) else { return false };
            if self.island(j, side) {
                return false;
            }
            if f == site {
                return true;
            }
            let (cx, cz) = self.centre(j);
            let (dx, dz) = ring.delta((xz.0, xz.1), (cx, cz));
            let deep = view.water_depth_m(i64::from(f.x), f.y, f.z);
            crate::body::motor_walk(view, xz, (xz.0 + dx, xz.1 + dz), site.y, r, wade_m.max(deep), headroom, step) == Some(f.y)
        })
    }

    /// [`RouteGraph::node_near`] among the nodes whose face `keep` accepts (STRIKE: a face
    /// from which a hunter's jaw band meets the prey's body).
    pub fn node_near_where(&self, site: Site, (x, z): (f64, f64), radius: u32, keep: impl Fn(Site) -> bool) -> Option<usize> {
        if let Some(i) = self.face(site).filter(|&i| keep(self.faces[i])) {
            return Some(i);
        }
        let v = self.voxel_m;
        let ring = self.route_wrap().metres(v);
        let (r, climb) = (i64::from(radius), i64::from(self.climb));
        let mut best: Option<(f64, usize)> = None;
        for dz in -r..=r {
            let nz = i64::from(site.z) + dz;
            let Some(nz) = self.route_wrap().z(nz) else { continue; };
            for dx in -r..=r {
                let nx = (i64::from(site.x) + dx).rem_euclid(i64::from(self.width)) as u32;
                for dy in -climb..=climb {
                    let ny = i64::from(site.y) + dy;
                    if ny < 0 {
                        continue;
                    }
                    let Some(j) = self.face(Site { x: nx, y: ny as u32, z: nz as u32 }).filter(|&j| keep(self.faces[j])) else {
                        continue;
                    };
                    let (cx, cz) = self.centre(j);
                    let (ddx, ddz) = ring.delta((x, z), (cx, cz));
                    let d = ddx * ddx + ddz * ddz;
                    // PATH-S0: a tie goes to the lower key, not the lower index.
                    if best.is_none_or(|(b, bj)| d < b || (d == b && self.node_key(j) < self.node_key(bj))) {
                        best = Some((d, j));
                    }
                }
            }
        }
        best.map(|(_, j)| j)
    }

    /// **HOUND-COST: the route distances of `nodes` alone** from node `from`, out to
    /// `max_steps`: for each listed node what [`RouteGraph::distances`] holds for it (`None`:
    /// not within `max_steps`), by the same breadth-first search on this thread's scratch,
    /// stopped once every listed node of `from`'s component is found (a node's distance is
    /// final when it is found; a node of another component is never found, so it is not
    /// waited for). No field is kept: a caller that reads a few nodes' distances does not pay
    /// for the whole field out to `max_steps` (World 5: 8-24 ms for one hungry hunter's walk
    /// to a carcass, every decision).
    pub fn distances_of(&self, from: usize, max_steps: u32, nodes: &[usize]) -> Vec<Option<u32>> {
        let home = self.components[from];
        // Each listed entry still to find (a node listed twice counts twice).
        let mut left = nodes.iter().filter(|&&j| self.components[j] == home).count();
        let out = search::with(|s| {
            let e = s.begin(self.faces.len());
            s.seen[from] = e;
            s.dist[from] = 0;
            s.queue.push(from as u32);
            left -= nodes.iter().filter(|&&n| n == from).count().min(left);
            let mut head = 0;
            while left > 0 && let Some(&i) = s.queue.get(head) {
                head += 1;
                let i = i as usize;
                let d = s.dist[i];
                if d >= max_steps {
                    continue;
                }
                for j in self.row(i) {
                    if s.seen[j] != e {
                        s.seen[j] = e;
                        s.dist[j] = d + 1;
                        s.queue.push(j as u32);
                        left -= nodes.iter().filter(|&&n| n == j).count().min(left);
                    }
                }
            }
            nodes.iter().map(|&j| (s.seen[j] == e).then(|| s.dist[j])).collect::<Vec<_>>()
        });
        debug_assert!(
            {
                let whole = self.distances(from, max_steps);
                nodes.iter().zip(&out).all(|(j, d)| whole.get(j).copied() == *d)
            },
            "HOUND-COST: the listed nodes' distances differ from the whole field's"
        );
        out
    }

    /// Route distances in steps from node `from`, out to `max_steps`: a step is one node
    /// to a neighbouring column (one voxel across).
    ///
    /// PATH-S7: the breadth-first search runs on this thread's dense scratch arrays
    /// ([`search::Scratch`], indexed by node and reused between searches), not a hash map;
    /// the map handed out is filled once from its visit list. Debug builds check it against
    /// [`RouteGraph::distances_oracle`], the search before PATH-S7.
    pub fn distances(&self, from: usize, max_steps: u32) -> FxHashMap<usize, u32> {
        let out = search::with(|s| {
            let e = s.begin(self.faces.len());
            s.seen[from] = e;
            s.dist[from] = 0;
            s.queue.push(from as u32);
            let mut head = 0;
            while let Some(&i) = s.queue.get(head) {
                head += 1;
                let i = i as usize;
                let d = s.dist[i];
                if d >= max_steps {
                    continue;
                }
                for j in self.row(i) {
                    if s.seen[j] != e {
                        s.seen[j] = e;
                        s.dist[j] = d + 1;
                        s.queue.push(j as u32);
                    }
                }
            }
            let mut out = FxHashMap::with_capacity_and_hasher(s.queue.len(), Default::default());
            out.extend(s.queue.iter().map(|&i| (i as usize, s.dist[i as usize])));
            out
        });
        debug_assert!(out == self.distances_oracle(from, max_steps), "PATH-S7: the dense search from node {from} out to {max_steps} differs from the oracle");
        out
    }

    /// M5: dense bounded distance to any source. The route graph's walk edges are
    /// reciprocal, including stacked faces and doors. Masked sources are ignored.
    /// `u16::MAX` means outside the field (and is never a finite distance).
    pub(crate) fn distances_multi(&self, sources: impl IntoIterator<Item = usize>, max_steps: u32) -> Vec<u16> {
        let mut dist = vec![u16::MAX; self.faces.len()];
        let mut queue = Vec::new();
        for i in sources {
            if self.is_node(i) && dist[i] != 0 {
                dist[i] = 0;
                queue.push(i);
            }
        }
        let limit = max_steps.min(u32::from(u16::MAX - 1));
        let mut head = 0;
        while let Some(&i) = queue.get(head) {
            head += 1;
            if u32::from(dist[i]) >= limit { continue }
            for j in self.row(i) {
                if dist[j] == u16::MAX {
                    dist[j] = dist[i] + 1;
                    queue.push(j);
                }
            }
        }
        dist
    }

    /// Highest live route node in a column under the local scan's ceiling (M5).
    pub(crate) fn highest_node_in(&self, x: u32, z: u32, top: u32) -> Option<usize> {
        self.index.column(x, z).filter(|&i| self.is_node(i) && self.faces[i].y <= top)
            .max_by_key(|&i| self.faces[i].y)
    }

    /// **PATH-S7's oracle**: [`RouteGraph::distances`] as it was before PATH-S7, on a hash
    /// map. Kept for the equality checks (debug builds, the `route_query_cost` probe).
    #[doc(hidden)]
    pub fn distances_oracle(&self, from: usize, max_steps: u32) -> FxHashMap<usize, u32> {
        let mut dist: FxHashMap<usize, u32> = FxHashMap::default();
        let mut queue = std::collections::VecDeque::new();
        dist.insert(from, 0);
        queue.push_back(from);
        while let Some(i) = queue.pop_front() {
            let d = dist[&i];
            if d >= max_steps {
                continue;
            }
            for j in self.row(i) {
                if let std::collections::hash_map::Entry::Vacant(e) = dist.entry(j) {
                    e.insert(d + 1);
                    queue.push_back(j);
                }
            }
        }
        dist
    }

    /// The neighbour of node `i` one step nearer the goal of `field` (a
    /// [`RouteGraph::distances`] from the goal), the lowest key ([`site_key`]) among equals;
    /// `None` at the goal or off the field.
    pub fn next_toward(&self, field: &FxHashMap<usize, u32>, i: usize) -> Option<usize> {
        let d = *field.get(&i)?;
        self.row(i)
            .filter_map(|j| field.get(&j).map(|&dj| (dj, self.node_key(j), j)))
            .filter(|&(dj, _, _)| dj < d)
            .min()
            .map(|(_, _, j)| j)
    }

    /// The map's width and depth in columns.
    pub(crate) fn width(&self) -> u32 {
        self.width
    }

    pub(crate) fn depth(&self) -> u32 {
        self.depth
    }

    /// PATH-S0: node `i`'s canonical key ([`site_key`] of its face), which every tie among
    /// nodes breaks on instead of the node's index.
    pub fn node_key(&self, i: usize) -> u64 {
        site_key(self.faces[i])
    }

    /// The voxel's size the graph was built at, metres.
    pub fn voxel_m(&self) -> f64 {
        self.voxel_m
    }

    /// **PIT-2, the point it steers at on its route**: from node `i` (where a body standing at
    /// `(x, z)` is on the graph), the farthest node of `field`'s route within `max_steps`
    /// steps of `i` to which the straight line from `(x, z)` is walkable on the graph
    /// ([`RouteGraph::walk_line`]), else the route's next node. A body steering at the next
    /// node, one column ahead, ran past it at its pace (two or three columns a controller
    /// period) and off the graph at a bend; steering further along a straight stretch, it has
    /// graph under its line the whole way. `None` at the goal or off the field.
    pub fn pursue(&self, field: &FxHashMap<usize, u32>, i: usize, (x, z): (f64, f64), max_steps: u32) -> Option<usize> {
        let mut at = self.next_toward(field, i)?;
        for _ in 1..max_steps {
            let Some(j) = self.next_toward(field, at) else { break };
            if !self.walk_line_to(i, (x, z), self.centre(j), j) {
                break;
            }
            at = j;
        }
        Some(at)
    }

    /// **PIT, the way out**: for a body standing on `site` off the graph with its centre at
    /// `xz`, the first face of the shortest way **its own body** can step back onto it — its
    /// own disc of radius `r` clear over `headroom` layers at each face's centre and at the
    /// midpoint of each step ([`crate::body::pose_clear`], the graph's own rule without the
    /// margin), each step to the neighbouring column's support face nearest its layer within
    /// `step` ([`VoxelView::nearest_support`], the motor's rule) and one the walker's motor
    /// takes ([`crate::body::motor_walk`]; SP-STUCK: the clearance rule alone admitted a step
    /// up onto the next shelf of a terraced slope that the motor refuses), into water no
    /// deeper than `wade_m` or than the water it steps from — out to `max_cols` columns round
    /// `site`. The first step is walked from `xz`, where the body stands, not from its face's
    /// centre (a body on a shelf narrower than its disc never stands there); when that fails
    /// but the body walks to its own face's centre and on from there, the way starts with
    /// `site` itself (walk to the centre first). The way ends on a face from which the graph
    /// is reached ([`RouteGraph::node_under`] within `own_cols`: never an island). `None`
    /// when the body is already on the graph or no such way exists in reach.
    #[allow(clippy::too_many_arguments)]
    pub fn way_on(
        &self,
        view: &VoxelView<'_>,
        site: Site,
        xz: (f64, f64),
        r: f64,
        headroom: u32,
        step: crate::StepLimits,
        wade_m: f64,
        own_cols: u32,
        max_cols: u32,
    ) -> Option<Site> {
        self.way_on_path(view, site, xz, r, headroom, step, wade_m, own_cols, max_cols).map(|p| p.0)
    }

    /// The same recovery walk, with its entry node and step count for a travel budget.
    #[allow(clippy::too_many_arguments)]
    pub fn way_on_path(
        &self,
        view: &VoxelView<'_>,
        site: Site,
        xz: (f64, f64),
        r: f64,
        headroom: u32,
        step: crate::StepLimits,
        wade_m: f64,
        own_cols: u32,
        max_cols: u32,
    ) -> Option<(Site, usize, u32)> {
        let v = self.voxel_m;
        let centre = |f: Site| ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
        let entry = |f: Site, at: (f64, f64)| self.node_under(view, f, at, r, headroom, step, wade_m, own_cols);
        if max_cols == 0 || entry(site, xz).is_some() {
            return None;
        }
        let clear = |x: f64, z: f64, y: u32| crate::body::pose_clear(view, x, z, y, r, headroom, step);
        let water = |f: Site| view.water_depth_m(i64::from(f.x), f.y, f.z);
        let recentre = self.recentres(view, site, xz, r, headroom, step, wade_m);
        let w = i64::from(self.width);
        let span = |a: i64, b: i64| {
            let d = (a - b).rem_euclid(w);
            d.min(w - d)
        };
        // Breadth first from `site`; each face remembers the first step of the way to it.
        let mut first: FxHashMap<Site, (Site, u32)> = FxHashMap::default();
        let mut queue = std::collections::VecDeque::new();
        first.insert(site, (site, 0));
        queue.push_back(site);
        while let Some(f) = queue.pop_front() {
            let (fx, fz) = centre(f);
            for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let nz = i64::from(f.z) + dz;
                let Some(nz) = self.route_wrap().z(nz) else { continue; };
                let nx = (i64::from(f.x) + dx).rem_euclid(w);
                if span(nx, i64::from(site.x)) > i64::from(max_cols) || self.route_wrap().dz(i64::from(site.z), i64::from(nz)).abs() > i64::from(max_cols) {
                    continue;
                }
                let Some(ny) = view.nearest_support(nx, nz as u32, f.y, step.down, step.up) else {
                    continue;
                };
                let n = Site { x: nx as u32, y: ny, z: nz as u32 };
                if first.contains_key(&n) {
                    continue;
                }
                let deep = water(n);
                if deep > wade_m && deep > water(f) + crate::body::LEVEL_TOLERANCE_M {
                    continue;
                }
                let (cx, cz) = centre(n);
                let (mx, mz) = (fx + 0.5 * dx as f64 * v, fz + 0.5 * dz as f64 * v);
                if !(clear(cx, cz, ny) && clear(mx, mz, f.y) && clear(mx, mz, ny)) {
                    continue;
                }
                // The motor's own walk: from where the body stands for the first step (else
                // via its face's centre, the way then starting there), centre to centre after.
                let walk = |from: (f64, f64)| {
                    let to = self.toward(from, (fx + dx as f64 * v, fz + dz as f64 * v));
                    crate::body::motor_walk(view, from, to, f.y, r, wade_m.max(deep), headroom, step) == Some(ny)
                };
                let way = if f == site {
                    if walk(xz) {
                        n
                    } else if recentre && walk((fx, fz)) {
                        site
                    } else {
                        continue;
                    }
                } else if walk((fx, fz)) {
                    first[&f].0
                } else {
                    continue;
                };
                let steps = first[&f].1 + 1;
                if let Some(entry) = entry(n, centre(n)) {
                    return Some((way, entry, steps));
                }
                first.insert(n, (way, steps));
                queue.push_back(n);
            }
        }
        None
    }

    /// Whether a body standing on `site` at `xz` may begin a walk by going to its face's
    /// centre (SP-STUCK): its disc stands clear there and its motor walks it there.
    #[allow(clippy::too_many_arguments)]
    fn recentres(
        &self,
        view: &VoxelView<'_>,
        site: Site,
        xz: (f64, f64),
        r: f64,
        headroom: u32,
        step: crate::StepLimits,
        wade_m: f64,
    ) -> bool {
        let v = self.voxel_m;
        let c = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
        let to = self.toward(xz, c);
        let deep = view.water_depth_m(i64::from(site.x), site.y, site.z);
        crate::body::pose_clear(view, c.0, c.1, site.y, r, headroom, step)
            && crate::body::motor_walk(view, xz, to, site.y, r, wade_m.max(deep), headroom, step) == Some(site.y)
    }

    /// `to` brought within half the ring of `from` (the motor's walk does not wrap).
    fn toward(&self, from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
        let ring = self.route_wrap().metres(self.voxel_m);
        let (dx, dz) = ring.delta((from.0, from.1), (to.0, to.1));
        (from.0 + dx, from.1 + dz)
    }

    /// **DROP, the jump down**: for a body standing on `site` off the graph, its centre at
    /// `xz`, with no walking way back on, the lowest jump down that lands where the graph is
    /// reachable — `None` when there is none. The pocket is the faces its own body walks to
    /// from `site` out to `max_cols` columns, each step one the motor itself admits
    /// ([`crate::body::motor_walk`]: stricter than the clearance rule alone), the first from
    /// `xz` where it stands (SP-STUCK: walked from its face's centre, which a body on a shelf
    /// narrower than its disc never reaches, the pocket ran up the slope to faces it could
    /// not reach, and it jumped from none), or via its face's centre when it walks there. A
    /// jump leaves a pocket face `f` over a neighbouring column with no support face within
    /// its `step` of `f`'s layer, or whose face within it lies under `f` and no pocket face
    /// walks onto (VH-ISLE: a step down its motor refuses, passed over above that face), the
    /// motor walking it to that edge (from `xz` on `site`), and
    /// lands on the support face nearest under `f` in that column or one further out (to
    /// `ceil(r / voxel) + 1` columns: a wide disc cannot land against the riser), past
    /// `step.down` and at most `reach` layers below `f`, its column open from the landing up
    /// to `f`'s headroom and every column passed over open from a step over the landing up
    /// (SP-STUCK: the next stair down a terraced slope, a voxel deep, is jumped over). The disc of radius `r` must stand clear over
    /// `headroom` layers at the landing's centre, else pressed to a side or corner of its
    /// column ([`DROP_LANDINGS`]; SP-STUCK: on a terraced slope each face has a riser behind
    /// it), the landing's water be no deeper than
    /// `wade_m`, and the graph be reached from it ([`RouteGraph::node_under`] within
    /// `own_cols`, else [`RouteGraph::way_on`] out to `max_cols`): never onto an island, nor
    /// back into its own pocket. Of those, the shallowest drop, then the nearest pocket face.
    /// Never a climb, and never a route: the graph's own edges stay within the step.
    ///
    /// **SP-STUCK-2, a jump in two**: when no landing reaches the graph, a landing in a lower
    /// pocket from which a jump of its own does ([`DROP_HOPS`]) is taken: the shallowest
    /// first jump, then the nearest pocket face. A seedporter on a shelf a voxel deep in a
    /// cliff of such shelves (s5, 2026-10-11) had its next shelf five layers down, itself
    /// cornered with the floor ten layers under it, both within its reach; no single jump
    /// reached its graph, so it never jumped, and starved there for hours.
    #[allow(clippy::too_many_arguments)]
    pub fn drop_way(
        &self,
        view: &VoxelView<'_>,
        site: Site,
        xz: (f64, f64),
        r: f64,
        headroom: u32,
        step: crate::StepLimits,
        reach: u32,
        wade_m: f64,
        own_cols: u32,
        max_cols: u32,
    ) -> Option<DropWay> {
        self.drop_way_hops(view, site, xz, r, headroom, step, reach, wade_m, own_cols, max_cols, DROP_HOPS, None)
    }

    /// **VH-ISLE, the scramble**: for a body standing on `site`, its centre at `xz`, cut off
    /// from its graph (on an island of it or on no node, [`RouteGraph::node_under`] within
    /// `own_cols` finding none) with no walking way back on and no jump, the step onto the
    /// nearest node off an island ([`RouteGraph::island`]) in one of the eight columns round
    /// its own, within its `step` of its layer: as a [`DropWay`] whose `land` is that node's
    /// face (at its centre, where its disc stands clear) and whose `edge` is the node's column
    /// on `site`'s layer. A diagonal step passes one of its two corner columns open over the
    /// higher face's headroom. `None` when there is none.
    ///
    /// On a slope steeper than its disc the motor's step is one way: walking down it judges the
    /// ground under its disc from the higher layer, walking up from the lower, where the slope
    /// beyond is a wall. A Veilhound walked three layers down along the world's depth edge onto
    /// a node with no neighbour and never walked back up (s2, m391); frondgrazers stood a
    /// voxel beside their main graph, one to three layers under it (s2 m411, s1 m871). Each was
    /// in a pocket of poses its motor never left, and stood there starving. Tried after the
    /// jump ([`RouteGraph::drop_way`]): the hound's scramble back up put it where its walk led
    /// it down into the pocket again, its jump on down put it on its main graph. An escape
    /// only, as DROP's jump is: no route takes a step its motor refuses.
    pub fn scramble_way(&self, view: &VoxelView<'_>, site: Site, xz: (f64, f64), headroom: u32, step: crate::StepLimits, own_cols: u32) -> Option<DropWay> {
        let side = Self::island_side(own_cols);
        let ring = self.route_wrap().metres(self.voxel_m);
        let w = i64::from(self.width);
        let mut best: Option<(f64, u64, Site)> = None;
        for dz in -1i64..=1 {
            for dx in -1i64..=1 {
                if (dx, dz) == (0, 0) {
                    continue;
                }
                let Some(nz) = self.route_wrap().z(i64::from(site.z) + dz) else { continue };
                let nx = (i64::from(site.x) + dx).rem_euclid(w);
                for ny in site.y.saturating_sub(step.down)..=site.y + step.up {
                    let n = Site { x: nx as u32, y: ny, z: nz };
                    let Some(j) = self.face(n) else { continue };
                    if self.island(j, side) {
                        continue;
                    }
                    if dx != 0 && dz != 0 {
                        let top = site.y.max(ny);
                        let open = |cx: i64, cz: i64| {
                            self.route_wrap().z(cz).is_some_and(|cz| !view.solid_in(cx.rem_euclid(w), cz, top + 1, top + headroom.max(1)))
                        };
                        if !(open(i64::from(site.x) + dx, i64::from(site.z)) || open(i64::from(site.x), i64::from(site.z) + dz)) {
                            continue;
                        }
                    }
                    let (ddx, ddz) = ring.delta(xz, self.centre(j));
                    let d = ddx * ddx + ddz * ddz;
                    let key = self.node_key(j);
                    if best.is_none_or(|(b, bk, _)| d < b || (d == b && key < bk)) {
                        best = Some((d, key, n));
                    }
                }
            }
        }
        best.map(|(_, _, land)| DropWay { from: site, land, edge: Site { x: land.x, y: site.y, z: land.z }, first: site, at: 0 })
    }

    /// **SP-CRAVE: [`RouteGraph::drop_way`], or else a jump into water** (Wrysk's DROP rule,
    /// 2026-10-06: "a trapped walker may jump down further than its normal step-down … escape
    /// only", extended to water): with no dry jump on offer (one jump or two), the lowest
    /// drop off the pocket's edge into water deeper than it wades, at most `water.reach_m`
    /// from its face down to the water's surface, onto a face clear for its body under that
    /// water, from which it gets out (`water.out`): never into water with no way out. The
    /// pocket, the edge and the columns passed over are the dry jump's.
    #[allow(clippy::too_many_arguments)]
    pub fn drop_way_into(
        &self,
        view: &VoxelView<'_>,
        site: Site,
        xz: (f64, f64),
        r: f64,
        headroom: u32,
        step: crate::StepLimits,
        reach: u32,
        wade_m: f64,
        own_cols: u32,
        max_cols: u32,
        water: &WaterDrop<'_>,
    ) -> Option<DropWay> {
        self.drop_way_hops(view, site, xz, r, headroom, step, reach, wade_m, own_cols, max_cols, DROP_HOPS, Some(water))
    }

    /// [`RouteGraph::drop_way`], with `hops` further jumps allowed after this one, and a jump
    /// into water last when `water` allows one.
    #[allow(clippy::too_many_arguments)]
    fn drop_way_hops(
        &self,
        view: &VoxelView<'_>,
        site: Site,
        xz: (f64, f64),
        r: f64,
        headroom: u32,
        step: crate::StepLimits,
        reach: u32,
        wade_m: f64,
        own_cols: u32,
        max_cols: u32,
        hops: u32,
        water_drop: Option<&WaterDrop<'_>>,
    ) -> Option<DropWay> {
        let wet_ok = water_drop.is_some_and(|w| w.reach_m > 0.0);
        if reach <= step.down && !wet_ok {
            return None;
        }
        let v = self.voxel_m;
        let centre = |f: Site| ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
        let on = |f: Site, p: (f64, f64)| self.node_under(view, f, p, r, headroom, step, wade_m, own_cols).is_some();
        let water = |f: Site| view.water_depth_m(i64::from(f.x), f.y, f.z);
        let recentre = self.recentres(view, site, xz, r, headroom, step, wade_m);
        let w = i64::from(self.width);
        let span = |a: i64, b: i64| {
            let d = (a - b).rem_euclid(w);
            d.min(w - d)
        };
        let dirs = [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)];
        // The pocket, breadth first from `site` (way_on's walking rule); each face remembers
        // the first step of the walk to it.
        let mut pocket: Vec<(Site, Site)> = vec![(site, site)];
        let mut seen: FxHashMap<Site, ()> = FxHashMap::default();
        seen.insert(site, ());
        let mut k = 0;
        while k < pocket.len() {
            let (f, first) = pocket[k];
            k += 1;
            let (fx, fz) = centre(f);
            for (dx, dz) in dirs {
                let nz = i64::from(f.z) + dz;
                let Some(nz) = self.route_wrap().z(nz) else { continue; };
                let nx = (i64::from(f.x) + dx).rem_euclid(w);
                if span(nx, i64::from(site.x)) > i64::from(max_cols) || self.route_wrap().dz(i64::from(site.z), i64::from(nz)).abs() > i64::from(max_cols) {
                    continue;
                }
                let Some(ny) = view.nearest_support(nx, nz as u32, f.y, step.down, step.up) else {
                    continue;
                };
                let n = Site { x: nx as u32, y: ny, z: nz as u32 };
                if seen.contains_key(&n) {
                    continue;
                }
                let deep = water(n);
                if deep > wade_m && deep > water(f) + crate::body::LEVEL_TOLERANCE_M {
                    continue;
                }
                // The motor's own walk (it is stricter than the clearance rule): from where
                // it stands for the first step, else via its face's centre; centre to centre
                // after.
                let walk = |from: (f64, f64)| {
                    let to = self.toward(from, (fx + dx as f64 * v, fz + dz as f64 * v));
                    crate::body::motor_walk(view, from, to, f.y, r, wade_m.max(deep), headroom, step) == Some(ny)
                };
                let first_step = if f == site {
                    if walk(xz) {
                        n
                    } else if recentre && walk((fx, fz)) {
                        site
                    } else {
                        continue;
                    }
                } else if walk((fx, fz)) {
                    first
                } else {
                    continue;
                };
                seen.insert(n, ());
                pocket.push((n, first_step));
            }
        }
        // The jumps off its edges: (layers, pocket order, from, landing, edge). A jump goes out
        // over the edge column (no face within the step of `f`) and lands on the support face
        // nearest under `f` in that column or one further out, up to the columns its disc spans
        // and one: a disc wider than half a voxel cannot land against the ledge's riser, so it
        // jumps out. The landing's column is open from the landing up to its headroom, and
        // every column it passes over from a step over the landing up.
        let out = (r / v).ceil().max(0.0) as i64 + 1;
        let mut jumps: Vec<(u32, usize, Site, Site, Site, u8)> = Vec::new();
        // SP-CRAVE: the jumps into water, as `jumps` (their layers counted to the surface).
        let mut wet: Vec<(u32, usize, Site, Site, Site, u8)> = Vec::new();
        for (order, &(f, _)) in pocket.iter().enumerate() {
            let (fx, fz) = centre(f);
            for (dx, dz) in dirs {
                let col = |k: i64| -> Option<(i64, u32)> {
                    let z = i64::from(f.z) + dz * k;
                    self.route_wrap().z(z).map(|z| ((i64::from(f.x) + dx * k).rem_euclid(w), z))
                };
                let Some((ex, ez)) = col(1) else { continue };
                // VH-ISLE: an edge is a column with no face within the step of `f`, or one
                // whose face within the step lies below `f` and that no pocket face walks onto:
                // a step down its motor refuses, which it can only jump. A Veilhound on a node
                // with no neighbour (s2 m391), its main graph nine layers under it three columns
                // on, had a face four under it in the next column that its disc did not stand
                // on: no edge, no jump, and it stood there starving.
                let refused = match view.nearest_support(ex, ez, f.y, step.down, step.up) {
                    None => None,
                    Some(ny) if ny < f.y && !seen.contains_key(&Site { x: ex as u32, y: ny, z: ez }) => Some(ny),
                    Some(_) => continue,
                };
                // The motor walks it to the edge: its centre to the column's boundary, less a
                // hair — from where it stands on `site` (along the edge's axis only), else
                // from its face's centre.
                let edge_walk = |from: (f64, f64)| {
                    let to = if dx != 0 {
                        (fx + (0.5 - 1e-3) * dx as f64 * v, from.1)
                    } else {
                        (from.0, fz + (0.5 - 1e-3) * dz as f64 * v)
                    };
                    let to = self.toward(from, to);
                    // SP-PROTEIN: a centre already at or past that point along the edge's axis
                    // is at the edge (its disc reaches over it, as the jump's own test reads).
                    // A body pressed back into the corner of a one-column perch stands there,
                    // and its walk "to the edge" went back into the wall behind it, so it found
                    // no jump and stayed (a seedporter on one column for hours, 2026-10-13).
                    let ahead = if dx != 0 { (to.0 - from.0) * dx as f64 } else { (to.1 - from.1) * dz as f64 };
                    if ahead <= 0.0 {
                        return true;
                    }
                    crate::body::motor_walk(view, from, to, f.y, r, wade_m.max(water(f)), headroom, step) == Some(f.y)
                };
                let reached = if f == site {
                    edge_walk(xz) || (recentre && edge_walk((fx, fz)))
                } else {
                    edge_walk((fx, fz))
                };
                if !reached {
                    continue;
                }
                let edge = Site { x: ex as u32, y: f.y, z: ez };
                for k in 1..=out {
                    let Some((nx, nz)) = col(k) else { break };
                    // A dry landing lies within `reach`; one under water may lie deeper.
                    let Some(ly) = view.nearest_support(nx, nz, f.y, if wet_ok { f.y } else { reach }, 0) else {
                        continue;
                    };
                    if ly + step.down >= f.y {
                        continue;
                    }
                    let depth = water(Site { x: nx as u32, y: ly, z: nz });
                    let into_water = depth > wade_m;
                    if into_water {
                        // Its drop to the surface, metres, within its reach into water.
                        let over = crate::surface_m(f.y, v) - (crate::surface_m(ly, v) + depth);
                        if !water_drop.is_some_and(|w| over <= w.reach_m) {
                            continue;
                        }
                    } else if f.y - ly > reach {
                        continue;
                    }
                    // SP-STUCK: a column it passes over may hold a step within its step up of
                    // the landing (the next stair of a terraced slope, which its landed disc
                    // straddles); only a rise past that stands in its way.
                    let open = |m: i64, lo: u32| col(m).is_some_and(|(cx, cz)| !view.solid_in(cx, cz, lo, f.y + headroom.max(1)));
                    // A refused step's own column is passed over above its face (under `f`;
                    // the landing's disc is judged clear of it below).
                    let over = |m: i64| match refused {
                        Some(ny) if m == 1 => (ly + step.up + 1).max(ny + 1),
                        _ => ly + step.up + 1,
                    };
                    if !open(k, ly + 1) || (1..k).any(|m| !open(m, over(m))) {
                        continue;
                    }
                    let land = Site { x: nx as u32, y: ly, z: nz };
                    // Its disc clear at the column's centre, else pressed to a side of it.
                    let Some(at) = (0..DROP_LANDINGS.len() as u8).find(|&at| {
                        let (x, z) = drop_landing(land, at, v, self.width);
                        crate::body::pose_penetration(view, x, z, ly, r, headroom, step) <= LANDING_TOLERANCE_M
                    }) else {
                        continue;
                    };
                    if into_water {
                        let over = crate::surface_m(f.y, v) - (crate::surface_m(ly, v) + depth);
                        wet.push(((over / v).ceil().max(0.0) as u32, order, f, land, edge, at));
                    } else {
                        jumps.push((f.y - ly, order, f, land, edge, at));
                    }
                }
            }
        }
        jumps.sort_by_key(|&(layers, order, _, _, _, at)| (layers, order, at));
        jumps.retain(|j| !seen.contains_key(&j.3));
        let way = |&(_, order, from, land, edge, at): &(u32, usize, Site, Site, Site, u8)| DropWay { from, land, edge, first: pocket[order].1, at };
        let direct = jumps.iter().find(|&&(_, _, _, land, _, at)| {
            let p = drop_landing(land, at, v, self.width);
            on(land, p) || self.way_on(view, land, p, r, headroom, step, wade_m, own_cols, max_cols).is_some()
        });
        if let Some(j) = direct {
            return Some(way(j));
        }
        // A jump in two: into a lower pocket with a jump on of its own. Each landing face is
        // asked once, from its first landing point.
        if hops > 0 && reach > step.down {
            let mut asked: FxHashMap<Site, ()> = FxHashMap::default();
            let two = jumps.iter().find(|&&(_, _, _, land, _, at)| {
                if asked.insert(land, ()).is_some() {
                    return false;
                }
                let p = drop_landing(land, at, v, self.width);
                self.drop_way_hops(view, land, p, r, headroom, step, reach, wade_m, own_cols, max_cols, hops - 1, None).is_some()
            });
            if let Some(j) = two {
                return Some(way(j));
            }
        }
        // SP-CRAVE: last, into water it gets out of: the lowest drop to the surface, then the
        // nearest pocket face. Each landing face is asked once.
        let Some(w) = water_drop else { return None };
        wet.sort_by_key(|&(layers, order, _, _, _, at)| (layers, order, at));
        wet.retain(|j| !seen.contains_key(&j.3));
        let mut asked: FxHashMap<Site, bool> = FxHashMap::default();
        wet.iter().find(|&&(_, _, _, land, _, _)| *asked.entry(land).or_insert_with(|| (w.out)(land))).map(way)
    }

    /// A wade can end only within the search square, with an open graph
    /// node at most `own_cols` farther away. The expanded square includes
    /// that node even if it lies across either seam or on a different level.
    fn has_wade_destination(&self, start: Site, max_cols: u32, own_cols: u32, open_min: usize) -> bool {
        if self.node_count() < open_min {
            return false;
        }
        let wrap = self.route_wrap();
        let r = i64::from(max_cols) + i64::from(own_cols);
        let (x, z) = (i64::from(start.x), i64::from(start.z));
        let xs = wrap.x_interval(x - r, x + r);
        let Some(zs) = wrap.z_interval(z - r, z + r) else { return false };
        zs.iter().any(|z| xs.iter().any(|x| self.index.column(x, z)
            .any(|i| self.is_node(i) && self.component_len(i) >= open_min)))
    }

    /// **WADE-OUT, the way out through the water**: for a body held on `site` — out of its
    /// depth, or on a pocket of its graph (a component under `open_min` nodes) — the walk its
    /// own body takes, out to `max_cols` columns round `site`, to a face whose water it wades
    /// (`wade_m`) and from which an open part of its graph is reached
    /// ([`RouteGraph::node_near`] within `own_cols`, on a component of at least `open_min`
    /// nodes). Water past its wade depth does not stop it; water past `under_m` (the depth it
    /// is under, and drowns in if it stays) it crosses on at most `max_under` faces. Of those
    /// ways, the one with the fewest faces under, then the fewest faces, whose goal `accept`
    /// takes. Each step is to the
    /// neighbouring column's support face nearest its layer within `step`
    /// ([`VoxelView::nearest_support`]), its disc clear at the face's centre and the step's
    /// midpoint, and the motor's own walk centre to centre ([`crate::body::motor_walk`]) at
    /// any depth. The faces from `site` to the goal, the deepest water on them and the number
    /// under; `None` when there is no such way in reach. An escape only, as DROP's jump is: no
    /// route ever wades past its body's depth.
    #[allow(clippy::too_many_arguments)]
    #[track_caller]
    pub fn wade_way(
        &self,
        view: &VoxelView<'_>,
        site: Site,
        r: f64,
        headroom: u32,
        step: crate::StepLimits,
        (wade_m, under_m, max_under): (f64, f64, u32),
        own_cols: u32,
        open_min: usize,
        max_cols: u32,
        accept: &mut dyn FnMut(Site) -> bool,
    ) -> Option<(Vec<Site>, f64, u32)> {
        self.search_wade_way::<true>(view, site, r, headroom, step, (wade_m, under_m, max_under),
            own_cols, open_min, max_cols, accept)
    }

    #[allow(clippy::too_many_arguments)]
    #[track_caller]
    fn search_wade_way<const CHECK_DESTINATION: bool>(
        &self,
        view: &VoxelView<'_>,
        site: Site,
        r: f64,
        headroom: u32,
        step: crate::StepLimits,
        (wade_m, under_m, max_under): (f64, f64, u32),
        own_cols: u32,
        open_min: usize,
        max_cols: u32,
        accept: &mut dyn FnMut(Site) -> bool,
    ) -> Option<(Vec<Site>, f64, u32)> {
        if max_cols == 0 {
            return None;
        }
        let v = self.voxel_m;
        let centre = |f: Site| ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
        let open = |f: Site| self.node_near(f, centre(f), own_cols).is_some_and(|n| self.component_len(n) >= open_min);
        let clear = |x: f64, z: f64, y: u32| crate::body::pose_clear(view, x, z, y, r, headroom, step);
        let water = |f: Site| view.water_depth_m(i64::from(f.x), f.y, f.z);
        let w = i64::from(self.width);
        let span = |a: i64, b: i64| {
            let d = (a - b).rem_euclid(w);
            d.min(w - d)
        };
        // Fewest faces under, then fewest faces: one face under outweighs every walk in the
        // window.
        let side = 2 * u64::from(max_cols) + 1;
        let heavy = side * side;
        let mut best: FxHashMap<Site, (u64, u32, Site)> = FxHashMap::default();
        let mut heap = std::collections::BinaryHeap::new();
        best.insert(site, (0, 0, site));
        heap.push(std::cmp::Reverse((0u64, site.x, site.y, site.z)));
        #[cfg(feature = "profile")]
        let report = {
            static TRACE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("CUBARIUM_WADE_TRACE").is_some());
            let caller = std::panic::Location::caller();
            move |nodes: usize, reached: bool| {
                if *TRACE {
                    eprintln!("WADE tick={} caller={} start={},{},{} radius={} head={} step={},{} depths={},{} under={} own={} open={} reach={} nodes={} reached={}",
                        view.tick, caller.line(), site.x, site.y, site.z, r, headroom, step.down, step.up,
                        wade_m, under_m, max_under, own_cols, open_min, max_cols, nodes, reached);
                }
            }
        };
        // Pay for the column scan only on walks that have already spread out.
        let mut checked_destination = false;
        while let Some(std::cmp::Reverse((cost, x, y, z))) = heap.pop() {
            let f = Site { x, y, z };
            let (c, under, _) = best[&f];
            if cost > c {
                continue;
            }
            if CHECK_DESTINATION && !checked_destination && best.len() >= 64 {
                checked_destination = true;
                if !self.has_wade_destination(site, max_cols, own_cols, open_min) {
                    #[cfg(feature = "profile")]
                    report(best.len(), false);
                    return None;
                }
            }
            if f != site && water(f) <= wade_m && open(f) && accept(f) {
                let mut faces = vec![f];
                let mut at = f;
                while at != site {
                    at = best[&at].2;
                    faces.push(at);
                }
                faces.reverse();
                let deepest = faces.iter().map(|&f| water(f)).fold(0.0, f64::max);
                #[cfg(feature = "profile")]
                report(best.len(), true);
                return Some((faces, deepest, under));
            }
            let (fx, fz) = centre(f);
            for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let nz = i64::from(f.z) + dz;
                let Some(nz) = self.route_wrap().z(nz) else { continue; };
                let nx = (i64::from(f.x) + dx).rem_euclid(w);
                if span(nx, i64::from(site.x)) > i64::from(max_cols) || self.route_wrap().dz(i64::from(site.z), i64::from(nz)).abs() > i64::from(max_cols) {
                    continue;
                }
                let Some(ny) = view.nearest_support(nx, nz as u32, f.y, step.down, step.up) else {
                    continue;
                };
                let n = Site { x: nx as u32, y: ny, z: nz as u32 };
                let previous = best.get(&n).map(|&(c, _, _)| c);
                // Even a dry edge costs one. An already cheaper visit wins
                // for either depth, without reading the water column.
                if previous.is_some_and(|c| c <= cost + 1) {
                    continue;
                }
                let is_under = water(n) > under_m;
                let n_under = under + u32::from(is_under);
                if n_under > max_under {
                    continue;
                }
                let n_cost = cost + 1 + if is_under { heavy } else { 0 };
                if is_under && previous.is_some_and(|c| c <= n_cost) {
                    continue;
                }
                let (cx, cz) = centre(n);
                let (mx, mz) = (fx + 0.5 * dx as f64 * v, fz + 0.5 * dz as f64 * v);
                if !(clear(cx, cz, ny) && clear(mx, mz, f.y) && (ny == f.y || clear(mx, mz, ny))) {
                    continue;
                }
                if crate::body::motor_walk(view, (fx, fz), (fx + dx as f64 * v, fz + dz as f64 * v), f.y, r, f64::INFINITY, headroom, step) != Some(ny) {
                    continue;
                }
                best.insert(n, (n_cost, n_under, f));
                heap.push(std::cmp::Reverse((n_cost, n.x, n.y, n.z)));
            }
        }
        #[cfg(feature = "profile")]
        report(best.len(), false);
        None
    }

    /// **WADE-OUT, a body's own wading pocket**: the faces a body of radius `r` walks to from
    /// `site` through water it wades (`wade_m`; the step and clearance rule of
    /// [`RouteGraph::way_on`]), and whether they all lie within `max_cols` columns of `site`
    /// (`true`: a pocket it cannot walk out of). When its walk reaches that far it stops
    /// there (`false`, the faces found so far); `site` deeper than it wades is no pocket
    /// (`false`, none). A juvenile wades shallower water than the adult its lineage's graph is
    /// built for, so a shallow on the graph's open water can be a pocket to it.
    #[allow(clippy::too_many_arguments)]
    pub fn wade_pocket(
        &self,
        view: &VoxelView<'_>,
        site: Site,
        r: f64,
        headroom: u32,
        step: crate::StepLimits,
        wade_m: f64,
        max_cols: u32,
    ) -> (bool, Vec<Site>) {
        let v = self.voxel_m;
        let water = |f: Site| view.water_depth_m(i64::from(f.x), f.y, f.z);
        if water(site) > wade_m {
            return (false, Vec::new());
        }
        let centre = |f: Site| ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
        let clear = |x: f64, z: f64, y: u32| crate::body::pose_clear(view, x, z, y, r, headroom, step);
        let w = i64::from(self.width);
        let span = |a: i64, b: i64| {
            let d = (a - b).rem_euclid(w);
            d.min(w - d)
        };
        let mut seen: FxHashMap<Site, ()> = FxHashMap::default();
        seen.insert(site, ());
        let mut pocket = vec![site];
        let mut k = 0;
        while k < pocket.len() {
            let f = pocket[k];
            k += 1;
            let (fx, fz) = centre(f);
            for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let nz = i64::from(f.z) + dz;
                let Some(nz) = self.route_wrap().z(nz) else { continue; };
                let nx = (i64::from(f.x) + dx).rem_euclid(w);
                let Some(ny) = view.nearest_support(nx, nz as u32, f.y, step.down, step.up) else {
                    continue;
                };
                let n = Site { x: nx as u32, y: ny, z: nz as u32 };
                if seen.contains_key(&n) || water(n) > wade_m {
                    continue;
                }
                let (cx, cz) = centre(n);
                let (mx, mz) = (fx + 0.5 * dx as f64 * v, fz + 0.5 * dz as f64 * v);
                if !(clear(cx, cz, ny) && clear(mx, mz, f.y) && (ny == f.y || clear(mx, mz, ny))) {
                    continue;
                }
                if span(nx, i64::from(site.x)) > i64::from(max_cols) || self.route_wrap().dz(i64::from(site.z), i64::from(nz)).abs() > i64::from(max_cols) {
                    return (false, pocket);
                }
                seen.insert(n, ());
                pocket.push(n);
            }
        }
        (true, pocket)
    }

    /// Node `i`'s neighbours on the graph, in row order (PATH-S4: masked nodes skipped).
    pub fn neighbours(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        self.row(i)
    }

    /// **EDGE: the route from node `from` to node `goal`**, at most `max_steps` steps (one
    /// node to a neighbouring column each): the nodes in order, `from` first and `goal`
    /// last; `None` when the two are in different components or no route is that short.
    /// A* on the columns walked, the wrapped x plus z span to the goal being a lower bound.
    ///
    /// PATH-S7: on this thread's dense scratch arrays ([`search::Scratch`]), with the open
    /// list's order as before (equal entries pop by key), so the route is the one
    /// [`RouteGraph::path_oracle`] finds; debug builds check that.
    pub fn path(&self, from: usize, goal: usize, max_steps: u32) -> Option<Vec<usize>> {
        let out = search::with(|s| {
            self.astar(s, from, goal, max_steps)?;
            let mut out = vec![goal];
            let mut k = goal;
            while k != from {
                k = s.parent[k] as usize;
                out.push(k);
            }
            out.reverse();
            Some(out)
        });
        debug_assert!(out == self.path_oracle(from, goal, max_steps), "PATH-S7: the dense route from node {from} to {goal} within {max_steps} differs from the oracle");
        out
    }

    /// **PATH-S7: whether node `goal` lies within `max_steps` route steps of node `from`**:
    /// exactly whether `distances(from, max_steps)` holds `goal`, by the bounded A* of
    /// [`RouteGraph::path`] (no route kept), which stops at the goal and answers at once
    /// across components, instead of the whole field. Every edge moves one column, so the
    /// wrapped column span the A* bounds with never falls by more than one a step: no node
    /// of a route within `max_steps` is pruned, and the goal is reached exactly when such a
    /// route exists. Debug builds check it against the field.
    pub fn reaches(&self, from: usize, goal: usize, max_steps: u32) -> bool {
        let out = search::with(|s| self.astar(s, from, goal, max_steps).is_some());
        debug_assert!(out == self.distances_oracle(from, max_steps).contains_key(&goal), "PATH-S7: the bounded A* from node {from} to {goal} within {max_steps} differs from the field");
        out
    }

    /// The A* of [`RouteGraph::path`] on scratch `s`: `Some(steps)` when it reached `goal`
    /// within `max_steps`, each reached node's parent in `s.parent` (the start its own).
    fn astar(&self, s: &mut search::Scratch, from: usize, goal: usize, max_steps: u32) -> Option<u32> {
        if self.components[from] != self.components[goal] {
            return None;
        }
        let wrap = self.route_wrap();
        let g = self.faces[goal];
        let h = |i: usize| -> u32 {
            let f = self.faces[i];
            (wrap.dx(i64::from(f.x), i64::from(g.x)).abs() + wrap.dz(i64::from(f.z), i64::from(g.z)).abs()) as u32
        };
        if h(from) > max_steps {
            return None;
        }
        let e = s.begin(self.faces.len());
        s.seen[from] = e;
        s.dist[from] = 0;
        s.parent[from] = from as u32;
        // PATH-S0: equal entries pop by key, not index.
        s.open.push(std::cmp::Reverse((h(from), 0u32, self.node_key(from), from)));
        while let Some(std::cmp::Reverse((_, d, _, i))) = s.open.pop() {
            if s.dist[i] < d {
                continue;
            }
            if i == goal {
                return Some(d);
            }
            for j in self.row(i) {
                let dj = d + 1;
                if dj + h(j) > max_steps || (s.seen[j] == e && s.dist[j] <= dj) {
                    continue;
                }
                s.seen[j] = e;
                s.dist[j] = dj;
                s.parent[j] = i as u32;
                s.open.push(std::cmp::Reverse((dj + h(j), dj, self.node_key(j), j)));
            }
        }
        None
    }

    /// **PATH-S7's oracle**: [`RouteGraph::path`] as it was before PATH-S7, on hash maps.
    /// Kept for the equality checks (debug builds, the `route_query_cost` probe).
    #[doc(hidden)]
    pub fn path_oracle(&self, from: usize, goal: usize, max_steps: u32) -> Option<Vec<usize>> {
        if self.components[from] != self.components[goal] {
            return None;
        }
        let wrap = self.route_wrap();
        let g = self.faces[goal];
        let h = |i: usize| -> u32 {
            let f = self.faces[i];
            (wrap.dx(i64::from(f.x), i64::from(g.x)).abs() + wrap.dz(i64::from(f.z), i64::from(g.z)).abs()) as u32
        };
        if h(from) > max_steps {
            return None;
        }
        let mut best: FxHashMap<usize, (u32, usize)> = FxHashMap::default();
        let mut open = std::collections::BinaryHeap::new();
        best.insert(from, (0, from));
        // PATH-S0: equal entries pop by key, not index.
        open.push(std::cmp::Reverse((h(from), 0u32, self.node_key(from), from)));
        while let Some(std::cmp::Reverse((_, d, _, i))) = open.pop() {
            if best.get(&i).is_some_and(|&(b, _)| b < d) {
                continue;
            }
            if i == goal {
                let mut out = vec![goal];
                let mut k = goal;
                while k != from {
                    k = best[&k].1;
                    out.push(k);
                }
                out.reverse();
                return Some(out);
            }
            for j in self.row(i) {
                let dj = d + 1;
                if dj + h(j) > max_steps || best.get(&j).is_some_and(|&(b, _)| b <= dj) {
                    continue;
                }
                best.insert(j, (dj, i));
                open.push(std::cmp::Reverse((dj + h(j), dj, self.node_key(j), j)));
            }
        }
        None
    }

    /// EDGE: where a body standing on node `path[0]` at `xz` heads on `path` (a
    /// [`RouteGraph::path`]): the farthest of its next `lookahead` nodes it can walk straight
    /// to ([`RouteGraph::walk_line`]), else the next node.
    pub fn waypoint(&self, path: &[usize], xz: (f64, f64), lookahead: usize) -> Option<(f64, f64)> {
        let next = *path.get(1)?;
        let far = path.iter().skip(2).take(lookahead.saturating_sub(1)).rev().find(|&&j| self.walk_line_to(path[0], xz, self.centre(j), j));
        Some(self.centre(*far.unwrap_or(&next)))
    }

    /// The centre of node `i`, metres `(x, z)`.
    pub fn centre(&self, i: usize) -> (f64, f64) {
        let f = self.faces[i];
        ((f64::from(f.x) + 0.5) * self.voxel_m, (f64::from(f.z) + 0.5) * self.voxel_m)
    }

    /// Whether the straight line from node `from` at `(x0, z0)` to `(x1, z1)` is walkable on
    /// the graph: sampled each half voxel, every column it enters holds a node joined to the
    /// last one by an edge (a diagonal crossing by two). On the walking graph
    /// ([`RouteGraph::for_walking`]) only its line edges count: a line steers a body off its
    /// route's centres, so it keeps the lines' slack.
    pub fn walk_line(&self, from: usize, xz: (f64, f64), end: (f64, f64)) -> bool {
        self.line_end(from, xz, end).is_some()
    }

    /// [`RouteGraph::walk_line`] to node `goal`'s level (DEN-FLOOD): the line is walkable
    /// **and** the node it ends on is `goal` itself, or, ending in another column than
    /// `goal`'s, a node within the mutual step of `goal`'s layer. The plain line test only
    /// asks for a node in each column, on any layer: a pack standing on the roof straight
    /// above its cave den had a "walkable" line of length zero to the den and stood there,
    /// homing, for good.
    pub fn walk_line_to(&self, from: usize, xz: (f64, f64), end: (f64, f64), goal: usize) -> bool {
        self.line_end(from, xz, end).is_some_and(|j| {
            let (f, g) = (self.faces[j], self.faces[goal]);
            j == goal || ((f.x, f.z) != (g.x, g.z) && f.y.abs_diff(g.y) <= self.climb)
        })
    }

    /// The node a walkable straight line from node `from` at `(x0, z0)` to `(x1, z1)` ends
    /// on ([`RouteGraph::walk_line`]); `None` when it is not walkable.
    fn line_end(&self, from: usize, (x0, z0): (f64, f64), (x1, z1): (f64, f64)) -> Option<usize> {
        let v = self.voxel_m;
        let ring = self.route_wrap().metres(v);
        let (dx, dz) = ring.delta((x0, z0), (x1, z1));
        let len = (dx * dx + dz * dz).sqrt();
        let n = ((len / (0.5 * v)).ceil() as usize).max(1);
        let adj: &Csr = self.lines.as_deref().unwrap_or(&self.adj);
        let row = |k: usize| adj[k].iter().copied().filter(move |&j| self.unmasked(j));
        let mut cur = from;
        for k in 1..=n {
            let t = k as f64 / n as f64;
            let (x, z) = (x0 + dx * t, z0 + dz * t);
            // A ring's z wall ends the line; a torus carries it over the seam.
            let cz = self.route_wrap().z((z / v).floor() as i64)?;
            let cx = ((x / v).floor() as i64).rem_euclid(i64::from(self.width)) as u32;
            let f = self.faces[cur];
            if f.x == cx && f.z == cz {
                continue;
            }
            let next = row(cur)
                .find(|&j| self.faces[j].x == cx && self.faces[j].z == cz)
                .or_else(|| row(cur).find_map(|k| row(k).find(|&j| self.faces[j].x == cx && self.faces[j].z == cz)));
            match next {
                Some(j) => cur = j,
                None => return None,
            }
        }
        Some(cur)
    }
}

/// Shared terrain columns for founding graphs on one immutably borrowed world.
/// Changing terrain or water requires dropping this cache and borrowing a new view.
pub struct FoundingL0<'a> {
    view: VoxelView<'a>,
    l0: crate::route_l0::SharedL0,
}

impl<'a> FoundingL0<'a> {
    pub fn new(view: &VoxelView<'a>) -> Self {
        Self {
            view: *view,
            l0: crate::route_l0::SharedL0::new(view),
        }
    }

    pub fn for_founder(
        &mut self,
        phys: &crate::FounderPhysiology,
        margin_m: f64,
    ) -> RouteGraph {
        let view = &self.view;
        if self.l0.lineages().len() >= crate::route_l0::MAX_LINEAGES {
            return RouteGraph::for_founder(view, phys, margin_m);
        }
        let wade = phys.wade_depth_m(&phys.adult_body());
        let lin = crate::route_l0::Lineage::of(phys, view.config.voxel_m, margin_m, margin_m, wade);
        let slot = self.l0.annotate(view, &[lin], cubarium_voxel::default_threads())[0];
        RouteGraph::from_raw(RawGraph::from_l0(view, &self.l0, slot))
    }
}

/// The faces a lineage's founders may be placed on (fix 2,
/// `design/handoffs/browser-stuck-in-crags-2026-10-01.md`): standable for its adult body,
/// in the **largest** component of the graph below. A founder with its disc in a wall can
/// move nowhere; one in a pocket of a few square metres eats it bare and cannot leave.
///
/// The graph is the disc's, not the column's, with `margin_m`
/// ([`crate::FoundingConfig::clearance_margin_m`]) added to the radius:
/// - a face is a node when the disc at its centre ([`crate::Pose::at_site`]) is clear of
///   solid over its headroom ([`crate::body::pose_clear`], the motion's own clearance);
/// - two neighbouring nodes within the lineage's mutual step are joined when the disc is
///   also clear at the midpoint between their centres, standing on either layer, so a
///   corner the swept disc meets between two clear centres cuts the edge;
/// - a climber's wall links ([`crate::wall_ascent`]) join as in [`route_components`].
///
/// The margin is why a corridor exactly as wide as the disc is not a way out: the live
/// body passes one only on its exact centre line.
pub fn founding_faces(
    view: &VoxelView<'_>,
    phys: &crate::FounderPhysiology,
    margin_m: f64,
) -> Vec<Site> {
    let c = view.config;
    let v = c.voxel_m;
    let body = phys.adult_body();
    let step = phys.step_limits(v);
    let room = body.headroom_voxels(v);
    let r = body.footprint_radius() + margin_m.max(0.0);
    let clear = |x: f64, z: f64, y: u32| crate::body::pose_clear(view, x, z, y, r, room, step);
    let faces: Vec<Site> = standable_faces(view, &body, phys.wade_depth_m(&body))
        .into_iter()
        // Its centre where the motor can hold it: no nearer the strip's `z` ends than its
        // radius (roster mechanics: a disc founded over the end could not move).
        .filter(|f| {
            let z = (f64::from(f.z) + 0.5) * v;
            c.topology.wraps_z() || (z + 1e-9 >= body.footprint_radius() && z <= f64::from(c.depth) * v - body.footprint_radius() + 1e-9)
        })
        .filter(|f| clear((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v, f.y))
        .collect();
    let index: FxHashMap<Site, usize> = faces.iter().enumerate().map(|(i, f)| (*f, i)).collect();
    let mut parent: Vec<usize> = (0..faces.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let join = |parent: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (root(parent, a), root(parent, b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    };
    let climb = step.mutual();
    for (i, f) in faces.iter().enumerate() {
        for (dx, dz) in [(1i64, 0i64), (0, 1)] {
            let nz = i64::from(f.z) + dz;
            let Some(nz) = c.wrap().z(nz) else { continue };
            let nx = (i64::from(f.x) + dx).rem_euclid(i64::from(c.width)) as u32;
            // The midpoint between the two centres, unwrapped on x: the disc's lookups wrap.
            let (mx, mz) = (
                (f64::from(f.x) + 0.5 + dx as f64 / 2.0) * v,
                (f64::from(f.z) + 0.5 + dz as f64 / 2.0) * v,
            );
            for ny in f.y.saturating_sub(climb)..=f.y + climb {
                let Some(&j) = index.get(&Site { x: nx, y: ny, z: nz as u32 }) else {
                    continue;
                };
                if clear(mx, mz, f.y) && clear(mx, mz, ny) {
                    join(&mut parent, i, j);
                }
            }
        }
    }
    if phys.climbs_walls {
        for (i, f) in faces.iter().enumerate() {
            for dir in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let crate::Face::Climb(top) =
                    crate::wall_ascent(view, i64::from(f.x), f.y, f.z, dir, room, step.up)
                else {
                    continue;
                };
                let to = Site {
                    x: (i64::from(f.x) + dir.0).rem_euclid(i64::from(c.width)) as u32,
                    y: top,
                    z: (i64::from(f.z) + dir.1) as u32,
                };
                if let Some(&j) = index.get(&to) {
                    join(&mut parent, i, j);
                }
            }
        }
    }
    let roots: Vec<usize> = (0..faces.len()).map(|i| root(&mut parent, i)).collect();
    let mut size: FxHashMap<usize, usize> = FxHashMap::default();
    for r in &roots {
        *size.entry(*r).or_default() += 1;
    }
    // The largest; a tie goes to the lowest root, so the answer is one component.
    let Some(big) = size
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        .map(|(r, _)| *r)
    else {
        return Vec::new();
    };
    faces
        .into_iter()
        .zip(roots)
        .filter(|(_, r)| *r == big)
        .map(|(f, _)| f)
        .collect()
}

/// One lineage's **route map** over a world: every face its adult body can stand on,
/// the walkable component of each under the lineage's climb, and the mouth columns a body
/// standing there could cover at any heading.
///
/// The observer (`voxel_edible_stock`) and the seeder's acceptance check ask the same
/// thing through it. Every rule in it is
/// one of the helpers above: [`standable_faces`], [`walkable_components`],
/// [`mouth_columns_from_face`], the mouth band and [`reachable_layers_of`].
pub struct RouteMap {
    /// The standable faces, in [`standable_faces`] order.
    pub faces: Vec<Site>,
    /// The walkable component of each face, in the order of `faces`.
    pub components: Vec<usize>,
    index: FxHashMap<Site, usize>,
    /// The union of mouth columns over every heading, per face: FOUND-PEAK, as one of a few
    /// shared [`MouthPatterns`] (offsets from the face's own column, in first-seen order),
    /// so a big body's hundreds of columns per face are not held once per face.
    pattern_of: Vec<u32>,
    patterns: MouthPatterns,
    /// From an `(x, z)` column back to every face whose mouth can cover it, ascending:
    /// `covering[starts[z·width + x]..starts[z·width + x + 1]]` (FOUND-PEAK: one flat
    /// index, not a vector per column).
    starts: Vec<u32>,
    covering: Vec<u32>,
    width: u32,
    depth: u32,
    body: Body,
    voxel_m: f64,
}

/// FOUND-PEAK: a route map's distinct mouth-column patterns. A pattern is a face's
/// [`mouth_columns_from_face`] as `(x − face.x, z − face.z)` offsets, kept in its order; a
/// face's columns are its face plus its pattern's offsets, exactly the columns it found.
/// Faces away from the world's edges share a handful of patterns.
#[derive(Default)]
struct MouthPatterns {
    starts: Vec<u32>,
    offsets: Vec<(i32, i32)>,
}

impl MouthPatterns {
    fn get(&self, k: u32) -> &[(i32, i32)] {
        let k = k as usize;
        &self.offsets[self.starts[k] as usize..self.starts[k + 1] as usize]
    }
}

/// A face's mouth columns as offsets from its own column. Every column is in `[0, width)`
/// and `[0, depth)` (`body::mouth_columns_each` wraps and clips), so the offsets are exact.
fn mouth_offsets(face: Site, cols: &[(i64, u32)]) -> Box<[(i32, i32)]> {
    cols.iter()
        .map(|&(x, z)| {
            let dx = i32::try_from(x - i64::from(face.x)).expect("a mouth column offset fits i32");
            let dz = i32::try_from(i64::from(z) - i64::from(face.z)).expect("a mouth column offset fits i32");
            (dx, dz)
        })
        .collect()
}

/// Classify the world's `x` columns and `z` rows by their probe offset sequences so
/// [`mouth_columns_from_face`] is evaluated once per distinct `(x_class, z_class)` pair in
/// first-seen face order. Every probe's `px` depends only on `(face.x, probe)` and its `pz`
/// only on `(face.z, probe)`, so two faces in the same `(x_class, z_class)` have identical
/// [`mouth_offsets`].
fn mouth_patterns_for_faces(
    view: &VoxelView<'_>,
    faces: &[Site],
    body: &Body,
) -> (MouthPatterns, Vec<u32>) {
    let c = view.config;
    let v = c.voxel_m;
    let width = i64::from(c.width);
    let wrap = c.wrap();
    let r = body.footprint_radius();
    let reach = body.mouth_reach_m;
    let axis = 2.0 * r + reach;
    let axis_steps = ((axis / (0.5 * v)).ceil() as usize).max(1);
    let side_steps = ((2.0 * r / (0.5 * v)).ceil() as usize).max(1);

    // Preserve Pose::forward and mouth_columns_each arithmetic and probe order exactly.
    let n_probes = HEADING_SAMPLES * ((axis_steps + 1) + (side_steps + 1));
    let mut probes_x: Vec<(f64, f64)> = Vec::with_capacity(n_probes);
    let mut probes_z: Vec<(f64, f64)> = Vec::with_capacity(n_probes);
    for k in 0..HEADING_SAMPLES {
        let heading = std::f64::consts::TAU * (k as f64) / (HEADING_SAMPLES as f64);
        let (fx, fz) = (heading.sin(), heading.cos());
        let (rx, rz) = (fz, -fx);
        for si in 0..=axis_steps {
            let d = axis * (si as f64) / (axis_steps as f64);
            probes_x.push((d * fx, 0.0));
            probes_z.push((d * fz, 0.0));
        }
        for ti in 0..=side_steps {
            let d = -r + 2.0 * r * (ti as f64) / (side_steps as f64);
            probes_x.push(((r + reach) * fx, d * rx));
            probes_z.push(((r + reach) * fz, d * rz));
        }
    }

    let floor_i64 = |q: f64| -> i64 {
        let t = q as i64;
        if (t as f64) > q { t - 1 } else { t }
    };
    let mut x_classes: FxHashMap<Box<[i32]>, usize> = FxHashMap::default();
    let mut x_class: Vec<usize> = Vec::with_capacity(c.width as usize);
    for x in 0..c.width {
        let cx = i64::from(x);
        let pose_x = (f64::from(x) + 0.5) * v;
        let seq: Box<[i32]> = probes_x
            .iter()
            .map(|&(dfx, drx)| {
                let px = floor_i64(((pose_x + dfx) + drx) / v);
                let ex = crate::body::wrap_x(px, width);
                i32::try_from(ex - cx).expect("a mouth column offset fits i32")
            })
            .collect();
        let next_id = x_classes.len();
        let id = *x_classes.entry(seq).or_insert(next_id);
        x_class.push(id);
    }

    let mut z_classes: FxHashMap<Box<[i32]>, usize> = FxHashMap::default();
    let mut z_class: Vec<usize> = Vec::with_capacity(c.depth as usize);
    for z in 0..c.depth {
        let cz = i64::from(z);
        let pose_z = (f64::from(z) + 0.5) * v;
        let seq: Box<[i32]> = probes_z
            .iter()
            .map(|&(dfz, drz)| {
                let pz = floor_i64(((pose_z + dfz) + drz) / v);
                match wrap.z(pz) {
                    Some(ez) => i32::try_from(i64::from(ez) - cz).expect("a mouth column offset fits i32"),
                    None => i32::MIN,
                }
            })
            .collect();
        let next_id = z_classes.len();
        let id = *z_classes.entry(seq).or_insert(next_id);
        z_class.push(id);
    }

    let num_z = z_classes.len();
    let mut class_to_pattern: Vec<u32> = vec![u32::MAX; x_classes.len() * num_z];
    let mut patterns = MouthPatterns { starts: vec![0], offsets: Vec::new() };
    let mut global: FxHashMap<Box<[(i32, i32)]>, u32> = FxHashMap::default();
    let mut pattern_of: Vec<u32> = Vec::with_capacity(faces.len());
    for f in faces {
        let cid = x_class[f.x as usize] * num_z + z_class[f.z as usize];
        let pid = match class_to_pattern[cid] {
            u32::MAX => {
                let pattern = mouth_offsets(*f, &mouth_columns_from_face(view, *f, body));
                let pid = *global.entry(pattern).or_insert_with_key(|p| {
                    patterns.offsets.extend_from_slice(p);
                    patterns.starts.push(u32::try_from(patterns.offsets.len()).expect("mouth patterns fit u32"));
                    (patterns.starts.len() - 2) as u32
                });
                class_to_pattern[cid] = pid;
                pid
            }
            pid => pid,
        };
        pattern_of.push(pid);
    }
    (patterns, pattern_of)
}

impl RouteMap {
    /// The route map of a founder lineage's **adult** body: its wade depth (a fraction of
    /// its height), its step up and down, and — for a climber — the walls it goes up and
    /// down.
    pub fn for_founder(view: &VoxelView<'_>, phys: &crate::FounderPhysiology) -> RouteMap {
        let body = phys.adult_body();
        RouteMap::new(
            view,
            body,
            phys.wade_depth_m(&body),
            // The physiology alone names no lineage: a door is solid here, as to every
            // lineage but the colonist's ([`RouteMap::for_lineage`]).
            RouteRule {
                step: phys.step_limits(view.config.voxel_m),
                climbs_walls: phys.climbs_walls,
                passes_doors: false,
            },
        )
    }

    /// [`RouteMap::for_founder`] with caller-supplied face components (such as a
    /// [`RouteGraph`]'s components in `habitat::route_map_on_graph`), skipping
    /// [`route_components`] when the caller replaces `components` immediately.
    pub fn for_founder_with_components(
        view: &VoxelView<'_>,
        phys: &crate::FounderPhysiology,
        components_of: impl FnOnce(&[Site]) -> Vec<usize>,
    ) -> RouteMap {
        let body = phys.adult_body();
        let wade_depth_m = phys.wade_depth_m(&body);
        Self::build_with_components(view, body, wade_depth_m, false, components_of)
    }

    /// DOOR-ROUTE: [`RouteMap::for_founder`] for lineage `founder` with physiology `phys`,
    /// passing doors when it does ([`crate::Founder::passes_doors`]).
    pub fn for_lineage(view: &VoxelView<'_>, founder: crate::Founder, phys: &crate::FounderPhysiology) -> RouteMap {
        let body = phys.adult_body();
        RouteMap::new(
            view,
            body,
            phys.wade_depth_m(&body),
            RouteRule {
                step: phys.step_limits(view.config.voxel_m),
                climbs_walls: phys.climbs_walls,
                passes_doors: founder.passes_doors(),
            },
        )
    }

    /// The route map of any body, wade depth and route rule.
    pub fn new(view: &VoxelView<'_>, body: Body, wade_depth_m: f64, rule: RouteRule) -> RouteMap {
        let room = body.headroom_voxels(view.config.voxel_m);
        Self::build_with_components(view, body, wade_depth_m, rule.passes_doors, |faces| {
            route_components(view, faces, rule, room)
        })
    }

    fn build_with_components(
        view: &VoxelView<'_>,
        body: Body,
        wade_depth_m: f64,
        passes_doors: bool,
        components_of: impl FnOnce(&[Site]) -> Vec<usize>,
    ) -> RouteMap {
        // DOOR-ROUTE: the rule's lineage reads solidity off its own passage view.
        let open = crate::passage_view(view, passes_doors);
        let view = &open;
        let c = view.config;
        let faces = standable_faces(view, &body, wade_depth_m);
        let components = components_of(&faces);
        let index: FxHashMap<Site, usize> =
            faces.iter().enumerate().map(|(i, f)| (*f, i)).collect();
        let (patterns, pattern_of) = mouth_patterns_for_faces(view, &faces, &body);
        // The column index: counted, then filled in face order, so every column's faces
        // come out ascending, as the per-column lists were pushed.
        let (width, depth) = (c.width, c.depth);
        let column = |f: Site, (dx, dz): (i32, i32)| -> usize {
            let (x, z) = (i64::from(f.x) + i64::from(dx), i64::from(f.z) + i64::from(dz));
            z as usize * width as usize + x as usize
        };
        let mut starts = vec![0u32; width as usize * depth as usize + 1];
        for (f, &k) in faces.iter().zip(&pattern_of) {
            for &o in patterns.get(k) {
                starts[column(*f, o) + 1] += 1;
            }
        }
        let mut total = 0u32;
        for s in starts.iter_mut() {
            total = total.checked_add(*s).expect("route map column index fits u32");
            *s = total;
        }
        // `starts[c + 1]` now ends column `c`; fill each column from its end down, faces in
        // descending order, so each column's slice ends ascending and `starts[c]` is its start.
        let mut covering = vec![0u32; total as usize];
        for (i, (f, &k)) in faces.iter().zip(&pattern_of).enumerate().rev() {
            for &o in patterns.get(k) {
                let c = column(*f, o);
                starts[c + 1] -= 1;
                covering[starts[c + 1] as usize] = i as u32;
            }
        }
        // Shift: column `c`'s start is now at `starts[c + 1]`.
        starts.remove(0);
        starts.push(total);
        RouteMap {
            faces,
            components,
            index,
            pattern_of,
            patterns,
            starts,
            covering,
            width,
            depth,
            body,
            voxel_m: c.voxel_m,
        }
    }

    /// Every face whose mouth can cover column `(x, z)`, ascending; none off the world.
    fn covering(&self, x: u32, z: u32) -> &[u32] {
        if x >= self.width || z >= self.depth {
            return &[];
        }
        let c = z as usize * self.width as usize + x as usize;
        &self.covering[self.starts[c] as usize..self.starts[c + 1] as usize]
    }

    /// Face `i`'s mouth columns into `out` (cleared first).
    fn columns_into(&self, i: usize, out: &mut Vec<(i64, u32)>) {
        out.clear();
        let f = self.faces[i];
        out.extend(
            self.patterns
                .get(self.pattern_of[i])
                .iter()
                .map(|&(dx, dz)| (i64::from(f.x) + i64::from(dx), (i64::from(f.z) + i64::from(dz)) as u32)),
        );
    }

    /// FOUND-PEAK: the heap this map holds, every container's capacity in bytes (a hash
    /// table's payload as its lower bound).
    pub fn heap_bytes(&self) -> usize {
        use cubarium_voxel::memory::HeapBytes;
        let mut r = cubarium_voxel::memory::Report::default();
        self.faces.heap_bytes(&mut r, "faces");
        self.components.heap_bytes(&mut r, "components");
        self.index.heap_bytes(&mut r, "index");
        self.pattern_of.heap_bytes(&mut r, "pattern_of");
        self.patterns.starts.heap_bytes(&mut r, "patterns.starts");
        self.patterns.offsets.heap_bytes(&mut r, "patterns.offsets");
        self.starts.heap_bytes(&mut r, "starts");
        self.covering.heap_bytes(&mut r, "covering");
        r.total()
    }

    /// The index of `site` among [`RouteMap::faces`], if a body can stand there.
    pub fn face(&self, site: Site) -> Option<usize> {
        self.index.get(&site).copied()
    }

    /// The walkable component a body standing on `site` is in.
    pub fn component_of(&self, site: Site) -> Option<usize> {
        self.face(site).map(|i| self.components[i])
    }

    /// The mouth columns of face `i`, over every heading.
    pub fn mouth_columns(&self, i: usize) -> Vec<(i64, u32)> {
        let mut out = Vec::new();
        self.columns_into(i, &mut out);
        out
    }

    /// Every face whose mouth takes from this foliage layer of `stand`: the diet
    /// accepts the stand's tissue, the layer holds stock, the layer's cell is in the
    /// mouth band from that face, and the model's own per-layer scan
    /// ([`reachable_layers_of`]) offers it to a mouth over that face's columns.
    pub fn faces_reaching_layer(
        &self,
        fv: &FloraView<'_>,
        view: &VoxelView<'_>,
        stand: &Stand,
        layer: &cubarium_voxel_flora::StandLayer,
        diet: Diet,
    ) -> Vec<usize> {
        let mut out = Vec::new();
        if !diet.accepts(fv.config.species(stand.species).trophic) || !(layer.edible() > 0.0) {
            return out;
        }
        let li = layer.foliage_index.unwrap_or(0);
        // Faces already judged for this layer (taken or not): each is judged once, in
        // first-seen order, as the scan of the list so far did.
        let mut judged: rustc_hash::FxHashSet<usize> = rustc_hash::FxHashSet::default();
        let mut cols = Vec::new();
        for column in layer_columns(view, stand, layer) {
            for &i in self.covering(column.0, column.1) {
                let i = i as usize;
                if !judged.insert(i) {
                    continue;
                }
                let band = mouth_crown_layers_at(self.faces[i].y, &self.body, self.voxel_m);
                if !band.contains(&layer.cell) {
                    continue;
                }
                self.columns_into(i, &mut cols);
                if reachable_layers_of(fv, view, stand, &cols, &band)
                    .iter()
                    .any(|(index, _)| *index == li)
                {
                    out.push(i);
                }
            }
        }
        out
    }

    /// Every face whose mouth takes from the ground-cover field cell `cell`
    /// (GROUNDCOVER-3; reach GROUNDCOVER-PARITY): from that face's band and over its mouth
    /// columns, a cover the diet accepts offers foliage above its grazing floor in a layer
    /// whose disc reaches one of those columns
    /// ([`cubarium_voxel_flora::GroundCover::offer_in_where`] with
    /// [`crate::body::field_disc_covers`], the live mouth's own read): the faces a stand of
    /// the cover's species and size on the cell's face would feed. Ascending face indices.
    pub fn faces_reaching_field(
        &self,
        fv: &FloraView<'_>,
        view: &VoxelView<'_>,
        cell: &cubarium_voxel_flora::FieldCell,
        diet: Diet,
    ) -> Vec<usize> {
        let accept = |sp: cubarium_voxel_flora::Species| diet.accepts(fv.config.species(sp).trophic);
        let width = i64::from(view.config.width);
        // No disc of the cell's covers reaches past this, at any size.
        let span = cell.stocks.iter().map(|s| cubarium_voxel_flora::reach_span(fv.config, s.species)).max().unwrap_or(0);
        let sx = i64::from(cell.site.x);
        let xs = (2 * span + 1).min(width);
        let mut judged: rustc_hash::FxHashSet<usize> = rustc_hash::FxHashSet::default();
        let mut out = Vec::new();
        let mut cols = Vec::new();
        for z in view.config.wrap().z_span(cell.site.z, span as u32).iter() {
            for k in 0..xs {
                let x = (sx - span.min((width - 1) / 2) + k).rem_euclid(width);
                for &i in self.covering(x as u32, z as u32) {
                    let i = i as usize;
                    if !judged.insert(i) {
                        continue;
                    }
                    let band = mouth_crown_layers_at(self.faces[i].y, &self.body, self.voxel_m);
                    self.columns_into(i, &mut cols);
                    let covers = |r: f64| crate::body::field_disc_covers(view, cell.site, r, &cols);
                    if cubarium_voxel_flora::GroundCover::offer_in_where(fv.config, cell, &band, accept, covers).is_some() {
                        out.push(i);
                    }
                }
            }
        }
        out.sort_unstable();
        out
    }

    /// Every face whose mouth takes from a ground pool (litter, carrion) at `site`: the
    /// live mouth reads a pool at the standing face's own height under one of its
    /// columns (`body::mouth_pool_site`).
    pub fn faces_reaching_pool(&self, site: Site) -> Vec<usize> {
        self.covering(site.x, site.z)
            .iter()
            .map(|&i| i as usize)
            .filter(|&i| self.faces[i].y == site.y)
            .collect()
    }
}

#[cfg(test)]
#[path = "ls_slow_tests.rs"]
mod ls_slow_tests;

#[cfg(test)]
#[path = "route_map_compact_tests.rs"]
mod route_map_compact_tests;

#[cfg(test)]
#[path = "route_graph_tests.rs"]
mod route_graph_tests;

#[cfg(test)]
#[path = "path_s0_tests.rs"]
mod path_s0_tests;

#[cfg(test)]
#[path = "path_s4_tests.rs"]
mod path_s4_tests;

#[cfg(test)]
#[path = "path_s5_tests.rs"]
mod path_s5_tests;

#[cfg(test)]
#[path = "path_s67_tests.rs"]
mod path_s67_tests;

#[cfg(test)]
#[path = "distances_of_tests.rs"]
mod distances_of_tests;

#[cfg(test)]
#[path = "path_export_tests.rs"]
mod path_export_tests;

#[cfg(test)]
#[path = "path_export_indep_tests.rs"]
mod path_export_indep_tests;

#[cfg(test)]
#[path = "wade_flood_tick_indep_tests.rs"]
mod wade_flood_tick_indep_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::{mouth_foliage_stand, mouth_foliage_stands};
    use crate::manifest::Founder;
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
    use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species as Plant};

    #[test]
    fn wade_destination_bound_matches_the_full_search_at_seams_and_masked_goals() {
        use cubarium_voxel::Topology;
        for topology in [Topology::Ring, Topology::Torus] {
            let world = World::empty(VoxelConfig {
                width: 22, depth: 22, height: 5, voxel_m: 1.0, topology, ..Default::default()
            });
            let start = Site { x: 2, y: 0, z: 2 };
            // The only open component is six columns away across the seam.
            // Its adjacent landing face lies exactly five columns from the start.
            for (x, z) in [(18, 2), (2, 18)] {
                let faces = vec![Site { x, y: 0, z }, Site { x, y: 0, z: z - 1 }];
                let graph = RouteGraph::from_raw(RawGraph {
                    index: NodeIndex::of_faces(22, 22, &faces), faces,
                    adj: Csr::from_lists(vec![vec![1], vec![0]]), lines: None,
                    climb: 1, width: 22, depth: 22, wrap_z: topology.wraps_z(), voxel_m: 1.0,
                });
                let across = x == 18 || topology.wraps_z();
                assert_eq!(graph.has_wade_destination(start, 5, 1, 2), across);
                assert!(!graph.has_wade_destination(start, 5, 0, 2));
                let (masked, _) = graph.rewet(&[(1, true)]);
                assert!(!masked.has_wade_destination(start, 22, 1, 2));
                for (g, reach, min) in [(&graph, 5, 2), (&graph, 4, 2), (&masked, 5, 2), (&masked, 5, 1)] {
                    let run = |bounded| {
                        let mut offers = Vec::new();
                        let mut accept = |f| { offers.push(f); offers.len() > 1 };
                        let limits = crate::StepLimits { up: 1, down: 1 };
                        let view = world.view();
                        let result = if bounded {
                            g.wade_way(&view, start, 0.1, 1, limits, (0.0, 0.0, 0), 1, min, reach, &mut accept)
                        } else {
                            g.search_wade_way::<false>(&view, start, 0.1, 1, limits, (0.0, 0.0, 0), 1, min, reach, &mut accept)
                        };
                        (result, offers)
                    };
                    let slow = run(false);
                    assert_eq!(slow.0.is_some(), across && reach == 5 && min <= g.node_count());
                    assert_eq!(run(true), slow);
                }
            }
        }
    }

    /// The same flat fixture `body`'s own tests use: 8 × 6 × 6 at 0.25 m, soil in
    /// 1..=2, so the ground is a support face at y = 2.
    fn flat_world() -> World {
        let mut world = World::empty(VoxelConfig {
            width: 8,
            height: 6,
            depth: 6,
            voxel_m: 0.25,
            ..VoxelConfig::default()
        });
        for z in 0..6 {
            for x in 0..8 {
                for y in 1..=2 {
                    world.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        world
    }

    /// The extracted scan **is** the live mouth: over every face and heading of a small
    /// planted world, the best stand `foliage_stands_in_layers` offers at the mouth's own
    /// layer range is exactly the stand `mouth_foliage_stand` picks, tie-break included.
    #[test]
    fn the_shared_scan_is_the_live_mouths_own_choice() {
        let world = flat_world();
        let view = world.view();
        let mut flora = Flora::new(FloraConfig::default());
        for (x, z, species, wood) in [
            (2i64, 2u32, Plant::Bloomcrown, 0.30),
            (5, 2, Plant::Bloomcrown, 0.12),
            (3, 3, Plant::Springturf, 0.05),
            (6, 4, Plant::Velvetpad, 0.05),
        ] {
            assert!(flora.apply(
                &world,
                FloraCommand::Seed {
                    x,
                    z,
                    species,
                    wood,
                },
            ));
        }
        let fv = flora.view();
        let body = crate::FounderPhysiology::frozen(Founder::Browser).adult_body();
        let layers = mouth_crown_layers_at(2, &body, view.config.voxel_m);
        let mut compared = 0usize;
        let mut hits = 0usize;
        for xi in 0..8 {
            for zi in 0..6 {
                for k in 0..HEADING_SAMPLES {
                    let heading = std::f64::consts::TAU * (k as f64) / (HEADING_SAMPLES as f64);
                    let pose = Pose {
                        x: (f64::from(xi) + 0.5) * 0.25,
                        z: (f64::from(zi) + 0.5) * 0.25,
                        heading_rad: heading,
                        y_m: 0.0,
                    };
                    let cols = mouth_columns_at(&view, &pose, &body);
                    let live = mouth_foliage_stand(&fv, &view, &cols, 2, &body, Diet::only(crate::Food::Foliage));
                    let shared =
                        foliage_stands_in_layers(&fv, &view, &cols, &layers, Diet::only(crate::Food::Foliage));
                    assert_eq!(
                        shared,
                        mouth_foliage_stands(&fv, &view, &cols, 2, &body, Diet::only(crate::Food::Foliage)),
                        "the diagnostic list is the shared scan"
                    );
                    let best =
                        shared
                            .iter()
                            .copied()
                            .fold(None, |best, (site, foliage)| match best {
                                None => Some((site, foliage)),
                                Some((bs, bf)) => {
                                    if foliage > bf || (foliage == bf && site < bs) {
                                        Some((site, foliage))
                                    } else {
                                        Some((bs, bf))
                                    }
                                }
                            });
                    assert_eq!(live, best, "at {pose:?}");
                    compared += 1;
                    hits += usize::from(live.is_some());
                }
            }
        }
        assert_eq!(compared, 8 * 6 * HEADING_SAMPLES);
        assert!(hits > 0, "the fixture has to put some crown in a mouth");
    }

    /// The band is a layer range, and it is the range the arithmetic in the contract
    /// says: two layers on a 0.125 m grid at a 0.25 m ceiling, one on a 0.25 m grid, and
    /// nothing at all for a ceiling of zero.
    #[test]
    fn a_metre_band_selects_the_layers_whose_slabs_it_overlaps() {
        assert_eq!(band_crown_layers(4, 0.125, 0.25), 5..=6);
        assert_eq!(band_crown_layers(4, 0.25, 0.25), 5..=5);
        assert_eq!(band_crown_layers(4, 0.25, 0.30), 5..=6);
        assert!(band_crown_layers(4, 0.25, 0.0).is_empty());
    }

    /// Two faces a column apart on one terrace are one component; a face a layer up is
    /// its own when the lineage cannot climb, and joins when it can.
    #[test]
    fn a_level_step_joins_and_a_rise_needs_the_climb() {
        let faces = [
            Site { x: 0, y: 3, z: 1 },
            Site { x: 1, y: 3, z: 1 },
            Site { x: 2, y: 4, z: 1 },
            Site { x: 7, y: 3, z: 1 },
        ];
        let comp = walkable_components(&faces, 8, 0);
        assert_eq!(comp[0], comp[1], "four-adjacent at one height");
        assert_ne!(comp[1], comp[2], "a rise is not a step without a climb");
        assert_eq!(comp[0], comp[3], "x wraps");
        let comp = walkable_components(&faces, 8, 1);
        assert_eq!(comp[1], comp[2], "one voxel of climb makes the rise a step");
    }

    /// Two terraces a voxel apart are one walkable component under the step rule and
    /// two without it: the observer's route question and the seeder's are the same
    /// question (`design/handoffs/voxel-founder-step-2026-09-22.md`, deliverable 2).
    #[test]
    fn the_step_rule_joins_two_terraces_and_a_climb_of_zero_does_not() {
        // A low shelf at y = 3 in columns 0..4 and a high one at y = 4 in 4..8, on one
        // row; the only way across is the riser between x = 3 and x = 4.
        let mut faces: Vec<Site> = Vec::new();
        for x in 0..4u32 {
            faces.push(Site { x, y: 3, z: 1 });
        }
        for x in 4..8u32 {
            faces.push(Site { x, y: 4, z: 1 });
        }
        let level = walkable_components(&faces, 8, 0);
        assert_eq!(
            level.iter().collect::<std::collections::HashSet<_>>().len(),
            2,
            "level adjacency leaves the two terraces apart"
        );
        let stepped = walkable_components(&faces, 8, 1);
        assert_eq!(
            stepped
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            1,
            "one voxel of climb makes the riser a route"
        );
        // Two voxels apart is still two components for a one-voxel climb.
        let mut apart = faces.clone();
        for f in apart.iter_mut().filter(|f| f.y == 4) {
            f.y = 5;
        }
        assert_eq!(
            walkable_components(&apart, 8, 1)
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            2,
            "a two-voxel riser is not a step for a one-voxel climb"
        );
    }

    #[test]
    fn mouth_pattern_classes_follow_body_scale_and_topology_inputs() {
        // Rebuild the call-local classes for each changed key, checking the actual
        // per-face mouth columns rather than a stored hash or a tuned world output.
        for topology in [cubarium_voxel::Topology::Ring, cubarium_voxel::Topology::Torus] {
            for voxel_m in [0.125, 0.3, 0.375] {
                let world = World::empty(VoxelConfig {
                    width: 7, height: 10, depth: 5, voxel_m, topology,
                    ..VoxelConfig::default()
                });
                let view = world.view();
                let mut body = crate::FounderPhysiology::frozen(Founder::Browser).adult_body();
                let faces: Vec<_> = (0..7).flat_map(|x| (0..5).map(move |z| Site { x, y: 0, z })).collect();
                for reach in [0.0, 0.17, 0.63] {
                    body.mouth_reach_m = reach;
                    let (patterns, ids) = mouth_patterns_for_faces(&view, &faces, &body);
                    for (face, id) in faces.iter().zip(ids) {
                        let got = patterns.get(id).to_vec();
                        let expected = mouth_offsets(*face, &mouth_columns_from_face(&view, *face, &body));
                        assert_eq!(got.as_slice(), expected.as_ref(), "{topology:?} {voxel_m} {reach} {face:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn route_map_class_dedup_matches_per_face_scan_and_shared_graph() {
        for topology in [cubarium_voxel::Topology::Ring, cubarium_voxel::Topology::Torus] {
            let mut world = World::empty(VoxelConfig {
                width: 12,
                height: 10,
                depth: 9,
                voxel_m: 0.25,
                topology,
                ..VoxelConfig::default()
            });
            for z in 0..9 {
                for x in 0..12 {
                    let h = 2 + ((x + z) % 2);
                    for y in 1..=h {
                        world.apply(WorldCommand::SetMaterial {
                            x: i64::from(x),
                            y,
                            z,
                            material: Material::Soil,
                        });
                    }
                    if x == 4 && z == 4 {
                        for y in 5..=6 {
                            world.apply(WorldCommand::SetMaterial {
                                x: i64::from(x),
                                y,
                                z,
                                material: Material::Rock,
                            });
                        }
                    }
                }
            }
            let view = world.view();
            let mut l0 = FoundingL0::new(&view);
            for founder in [Founder::Browser, Founder::Loftstrider, Founder::Blind, Founder::Capgnawer] {
                let phys = crate::FounderPhysiology::frozen(founder);
                let body = phys.adult_body();
                let wade = phys.wade_depth_m(&body);
                let room = body.headroom_voxels(view.config.voxel_m);
                let direct_faces: Vec<Site> = (0..view.config.height)
                    .flat_map(|y| {
                        let v = &view;
                        (0..v.config.width).flat_map(move |x| {
                            (0..v.config.depth).filter_map(move |z| {
                                let xi = i64::from(x);
                                (v.is_support(xi, y, z)
                                    && v.water_depth_m(xi, y, z) <= wade
                                    && has_headroom(v, xi, y, z, room))
                                .then_some(Site { x, y, z })
                            })
                        })
                    })
                    .collect();
                assert_eq!(standable_faces(&view, &body, wade), direct_faces);
                let map = RouteMap::for_founder(&view, &phys);
                let mut ref_patterns: std::collections::HashMap<Box<[(i32, i32)]>, u32> =
                    std::collections::HashMap::new();
                let mut ref_starts = vec![0u32];
                let mut ref_offsets = Vec::new();
                let mut ref_pattern_of = Vec::with_capacity(map.faces.len());
                for f in &map.faces {
                    let pat = mouth_offsets(*f, &mouth_columns_from_face(&view, *f, &body));
                    let id = *ref_patterns.entry(pat).or_insert_with_key(|pat| {
                        ref_offsets.extend_from_slice(pat);
                        ref_starts.push(u32::try_from(ref_offsets.len()).expect("offset count fits in u32"));
                        (ref_starts.len() - 2) as u32
                    });
                    ref_pattern_of.push(id);
                }
                assert_eq!(map.pattern_of, ref_pattern_of, "{founder:?} on {topology:?}");
                assert_eq!(map.patterns.starts, ref_starts, "{founder:?} on {topology:?}");
                assert_eq!(map.patterns.offsets, ref_offsets, "{founder:?} on {topology:?}");

                let graph_shared = l0.for_founder(&phys, 0.05);
                let graph_direct = RouteGraph::for_founder(&view, &phys, 0.05);
                assert_eq!(graph_shared.faces, graph_direct.faces);
                for (i, site) in graph_shared.faces.iter().enumerate() {
                    assert_eq!(graph_shared.component_of(*site), graph_direct.component_of(*site));
                    assert_eq!(
                        graph_shared.neighbours(i).collect::<Vec<_>>(),
                        graph_direct.neighbours(i).collect::<Vec<_>>()
                    );
                }
                let custom: Vec<usize> = (0..map.faces.len()).map(|i| i ^ 3).collect();
                let with_comp = RouteMap::for_founder_with_components(&view, &phys, |_| custom.clone());
                assert_eq!(with_comp.faces, map.faces);
                assert_eq!(with_comp.pattern_of, map.pattern_of);
                assert_eq!(with_comp.starts, map.starts);
                assert_eq!(with_comp.covering, map.covering);
                assert_eq!(with_comp.components, custom);
            }
        }
    }
}

cubarium_voxel::heap_struct!(RouteGraph {
    faces,
    components,
    index,
    adj,
    lines,
    wet,
    stamp
});
crate::memory::owner!(Csr { vectors [off, to] maps [] fields [] });
crate::memory::owner!(NodeIndex { vectors [remap] maps [] fields [cols] });
crate::memory::owner!(RouteTerrain { vectors [above, node_of] maps [] fields [shape] });
crate::memory::owner!(RouteWater { vectors [faces, cells, col, wet, chunk_max] maps [] fields [] });

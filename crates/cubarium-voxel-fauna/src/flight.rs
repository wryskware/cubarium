//! **Flight** (F1, `design/predation-and-flight-2026-09-28.md` §3; Brief F1 in
//! `design/handoffs/voxel-flight-2026-09-28.md`): the geometry a flyer moves, perches and
//! senses with. The tick's rules (costs, takeoffs, sips) are in `step/act.rs`; this module
//! answers the questions they ask of the world.
//!
//! - **The body** is a vertical disc of radius `span / 2`, standing its current height
//!   tall on its base `y_m`. Air is any cell not solid and not
//!   under a column's standing water; the disc never overlaps a solid cell, and its base
//!   never goes under the water's surface in any column it covers.
//! - **The ceiling** is `band_max_m` over the top of the support face directly below the
//!   body's centre column (its `site`).
//! - **Crowns are passable**: inside a crown's foliage layer (the centre's cell) the speed
//!   cap is `foliage_speed_factor` of the open air's. A flyer descending onto a leafy
//!   layer's top at its centre column lands on it (`CrownTop`); one rising into a layer's
//!   underside hangs there (`Underside`), so it never climbs up through a crown.
//! - **Perches** (§3.4): a support face's top, a crown layer's top, a latticevine-covered
//!   face it presses against while descending, and an underside (a crown layer's or a
//!   solid overhang's) it rises into.

use cubarium_voxel::VoxelView;
use cubarium_voxel::weather::{DayClock, EcologyClocks, NATURE_DAY_S};
use cubarium_voxel_flora::{Face as VineFace, FaceDir, FaceLayer, FloraView, Site, SpurPhase, StandLayer};

use crate::{Animal, Bloom, ConeHit, Flight, FounderPhysiology, MobilityMode, Perch, PerchAnchor, PerchKind, surface_m};

/// Float slack on heights and contacts, metres.
pub(crate) const EPS: f64 = 1e-9;
/// How near a flyer's disc must come to a wall to cling to it, metres.
pub(crate) const CLING_M: f64 = 0.01;
/// How near a walker's footprint must come to a wall to be **pressed** against it, metres:
/// a glider's vine climb starts there, and (SEEDPORTER-POLLEN) a body that carries pollen
/// touches a covered face that near. A sweep stops within float dust of it.
pub(crate) const PRESSED_M: f64 = 0.02;
/// How far a perch's height may drift from the body's before the perch is gone, metres
/// (a crown that grew a stage, a face that changed): a millimetre.
pub(crate) const PERCH_SLACK_M: f64 = 1e-3;
/// A horizontal move shorter than this went nowhere, metres: float dust from a slide's
/// bisection against a wall (BW-STARVE-FIX's unmoved takeoff).
pub(crate) const STILL_M: f64 = 1e-6;

/// Multiply a rate per sim second by this to get the rate per game second.
pub(crate) fn sim_seconds_per_game_second(day: &DayClock) -> f64 {
    let day_s = day.day_s();
    let day_s = if day_s > 0.0 { day_s } else { EcologyClocks::DEFAULT.day_s };
    day_s / NATURE_DAY_S
}

/// A flyer's body for collision: the disc's radius and the body's height, metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shape {
    pub r: f64,
    pub h: f64,
}

impl Shape {
    /// The shape of a body holding `body` of structure: the span's disc (the table's, at
    /// every size: the collision sphere is `span_m / 2`) and the body's current height.
    pub(crate) fn of(phys: &FounderPhysiology, flight: &Flight, body: f64) -> Shape {
        Shape {
            r: 0.5 * flight.span_m,
            h: phys.body_at(body).height_m.max(1e-6),
        }
    }
}

fn wrap(x: i64, width: u32) -> i64 {
    x.rem_euclid(i64::from(width))
}

/// **WRAP-FAUNA: the row a `z` (metres) falls in**: wrapped onto the world on a torus; `None`
/// off a ring's front or back, or for a `z` that is not finite.
fn row_of(c: &cubarium_voxel::Config, z: f64) -> Option<u32> {
    let cz = (z / c.voxel_m).floor();
    if !cz.is_finite() {
        return None;
    }
    c.wrap().z(cz as i64)
}

/// WRAP-FAUNA: the rows `lo ..= hi` (unwrapped) a reach covers: cut at a ring's walls; on a
/// torus unwrapped, at most the depth of them (each row once), as the columns' are round the
/// ring.
fn rows_reached(c: &cubarium_voxel::Config, lo: i64, hi: i64) -> (i64, i64) {
    let d = i64::from(c.depth);
    if c.topology.wraps_z() { (lo, hi.min(lo + d - 1)) } else { (lo.max(0), hi.min(d - 1)) }
}

/// WRAP-FAUNA: coordinate `b` moved by whole periods to the copy nearest `p` (`period` 0:
/// as it is), as a face's `x` is taken round the ring to the copy nearest the body.
fn nearest_copy(b: f64, p: f64, period: f64) -> f64 {
    if period > 0.0 { b + ((p - b) / period).round() * period } else { b }
}

/// The columns (unwrapped `x`, `z` on the world) a disc at `(x, z)` of radius `r` overlaps
/// strictly, or `None` when it leaves a ring's strip in `z` (the edge is a wall). On a torus
/// it never leaves: the rows it overlaps are wrapped, the overlap tested in its own frame.
fn disc_columns(view: &VoxelView<'_>, x: f64, z: f64, r: f64) -> Option<Vec<(i64, u32)>> {
    let c = view.config;
    let v = c.voxel_m;
    let wrap = c.wrap();
    if !wrap.wrap_z && (z - r < -EPS || z + r > f64::from(c.depth) * v + EPS) {
        return None;
    }
    let (x0, x1) = (((x - r) / v).floor() as i64, ((x + r) / v).floor() as i64);
    let (z0, z1) = (((z - r) / v).floor() as i64, ((z + r) / v).floor() as i64);
    let mut out = Vec::with_capacity(4);
    for cx in x0..=x1 {
        for cz in z0..=z1 {
            let Some(zw) = wrap.z(cz) else {
                continue;
            };
            let qx = x.clamp(cx as f64 * v, (cx as f64 + 1.0) * v);
            let qz = z.clamp(cz as f64 * v, (cz as f64 + 1.0) * v);
            let (dx, dz) = (x - qx, z - qz);
            if dx * dx + dz * dz < r * r || (cx as f64 * v <= x && x < (cx as f64 + 1.0) * v && cz as f64 * v <= z && z < (cz as f64 + 1.0) * v) {
                out.push((cx, zw));
            }
        }
    }
    Some(out)
}

/// The row a height falls in, rounding a height on a cell boundary up into the cell above.
pub(crate) fn row_at(y: f64, v: f64) -> i64 {
    ((y + EPS) / v).floor() as i64
}

/// The support face directly below a point: the highest support face of column `(x, z)`
/// whose top is at or under `y_m`.
pub(crate) fn support_below(view: &VoxelView<'_>, x: f64, z: f64, y_m: f64) -> Option<Site> {
    let c = view.config;
    let v = c.voxel_m;
    let cz = row_of(c, z)?;
    let cx = wrap((x / v).floor() as i64, c.width);
    let top_row = row_at(y_m, v) - 1;
    if top_row < 0 {
        return None;
    }
    let y = view.highest_support_in(cx, cz, 0, top_row.min(i64::from(u32::MAX)) as u32)?;
    Some(Site {
        x: cx as u32,
        y,
        z: cz,
    })
}

/// The top of the solid (and the standing water on it) under `base` in one column:
/// `(top, the support face, the depth of the water on it)`.
fn column_floor(view: &VoxelView<'_>, cx: i64, cz: u32, base: f64) -> Option<(f64, Site, f64)> {
    let c = view.config;
    let v = c.voxel_m;
    let top_row = row_at(base, v) - 1;
    if top_row < 0 {
        return None;
    }
    let wx = wrap(cx, c.width);
    let y = view.highest_support_in(wx, cz, 0, top_row as u32)?;
    let solid = surface_m(y, v);
    let water = view.standing_depth_m(wx, y, cz);
    Some((
        solid + water,
        Site {
            x: wx as u32,
            y,
            z: cz,
        },
        water,
    ))
}

/// Whether a body of `shape` with its base at `base` and its centre at `(x, z)` overlaps a
/// solid cell, stands under the standing water of a column it covers, leaves the strip,
/// or reaches out of the world.
pub(crate) fn blocked(view: &VoxelView<'_>, shape: Shape, x: f64, z: f64, base: f64) -> bool {
    let c = view.config;
    let v = c.voxel_m;
    if !(base >= 0.0) || !x.is_finite() || !z.is_finite() {
        return true;
    }
    let Some(cols) = disc_columns(view, x, z, shape.r) else {
        return true;
    };
    let lo = row_at(base, v);
    let hi = (((base + shape.h - EPS) / v).ceil() as i64 - 1).max(lo);
    if hi >= i64::from(c.height) {
        return true;
    }
    for (cx, cz) in cols {
        let wx = wrap(cx, c.width);
        if view.solid_in(wx, cz, lo as u32, hi as u32) {
            return true;
        }
        if let Some((top, _, water)) = column_floor(view, cx, cz, base) {
            if water > 0.0 && top > base + EPS {
                return true;
            }
        }
    }
    false
}

/// The highest floor under the disc: solid tops and standing water, over every column the
/// disc covers. `(height, the face, the water's depth on it)`; `None` over a bottomless
/// disc.
pub(crate) fn floor_under(view: &VoxelView<'_>, shape: Shape, x: f64, z: f64, base: f64) -> Option<(f64, Site, f64)> {
    let cols = disc_columns(view, x, z, shape.r)?;
    let mut best: Option<(f64, Site, f64)> = None;
    for (cx, cz) in cols {
        if let Some(f) = column_floor(view, cx, cz, base) {
            if best.is_none_or(|b| f.0 > b.0) {
                best = Some(f);
            }
        }
    }
    best
}

/// The lowest solid over the disc whose bottom is at or above `top`: `(its bottom, the
/// cell)`, looking at most `look_m` up.
fn roof_over(view: &VoxelView<'_>, shape: Shape, x: f64, z: f64, top: f64, look_m: f64) -> Option<(f64, (u32, u32, u32))> {
    let c = view.config;
    let v = c.voxel_m;
    let cols = disc_columns(view, x, z, shape.r)?;
    let from = (((top - EPS) / v).ceil() as i64).max(0);
    let to = (((top + look_m) / v).ceil() as i64).min(i64::from(c.height) - 1);
    let mut best: Option<(f64, (u32, u32, u32))> = None;
    for (cx, cz) in cols {
        let wx = wrap(cx, c.width);
        if from > to || !view.solid_in(wx, cz, from as u32, to as u32) {
            continue;
        }
        for y in from..=to {
            if view.is_solid(wx, y as u32, cz) {
                let b = y as f64 * v;
                if best.is_none_or(|(bb, _)| b < bb) {
                    best = Some((b, (wx as u32, y as u32, cz)));
                }
                break;
            }
        }
    }
    best
}

/// The clear height over the body's top across its whole disc to the first solid, looking
/// at most `cap` up (`cap` when nothing is there).
pub(crate) fn overhead_clear(view: &VoxelView<'_>, shape: Shape, x: f64, z: f64, base: f64, cap: f64) -> f64 {
    let top = base + shape.h;
    roof_over(view, shape, x, z, top, cap).map_or(cap, |(bottom, _)| (bottom - top).clamp(0.0, cap))
}

/// The clear height over the base in the centre's column, to the first solid or water
/// cell, looking at most `cap` up (`cap` when nothing is there).
pub(crate) fn clear_height(view: &VoxelView<'_>, x: f64, z: f64, base: f64, cap: f64) -> f64 {
    let c = view.config;
    let v = c.voxel_m;
    let Some(cz) = row_of(c, z) else {
        return 0.0;
    };
    let cx = wrap((x / v).floor() as i64, c.width);
    let from = row_at(base, v).max(0);
    let to = (((base + cap) / v).ceil() as i64).min(i64::from(c.height) - 1);
    for y in from..=to {
        let yy = y as u32;
        if view.is_solid(cx, yy, cz) {
            return (y as f64 * v - base).clamp(0.0, cap);
        }
        let f = view.free_at(cx, yy, cz);
        if f > 0.0 && y as f64 * v > base + EPS {
            return (y as f64 * v - base).clamp(0.0, cap);
        }
    }
    cap
}

/// Whose foliage layer a crown read found ([`crown_layers_at`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CrownOwner {
    /// The stand rooted on this site, in this place on its face (STILL-REST-4: a face may
    /// hold a second plant beneath its top one, `FaceLayer::Under`, whose layers are read
    /// here too).
    Stand(Site, FaceLayer),
    /// `species`' cover on the ground-cover field cell keyed by `site` (GC-PERCH).
    Field { site: Site, species: cubarium_voxel_flora::Species },
}

impl CrownOwner {
    /// The stand's site and its place on the face, `None` for a field cell's cover (no
    /// fruit, no stem to climb).
    pub(crate) fn stand_in(self) -> Option<(Site, FaceLayer)> {
        match self {
            CrownOwner::Stand(site, place) => Some((site, place)),
            CrownOwner::Field { .. } => None,
        }
    }

    /// The anchor of a perch on `layer` of this owner.
    pub(crate) fn anchor(self, layer: &StandLayer) -> PerchAnchor {
        let layer = foliage_layer_index(layer);
        match self {
            CrownOwner::Stand(site, _) => PerchAnchor::Stand { site, layer },
            CrownOwner::Field { site, species } => PerchAnchor::Field { site, species, layer },
        }
    }
}

/// Every foliage-bearing layer holding foliage of a stand whose disc covers column
/// `(cx, cz)`, then of a ground-cover field cell's cover whose disc covers it (GC-PERCH): a
/// cover's layers are those a stand of its species and per-face size on the cell's face has
/// ([`cubarium_voxel_flora::stock_layers`]), tested with the stands' own disc
/// ([`crate::body::disc_covers`]), so a flyer lands, perches and shelters on field cover as on
/// a stand of it. `(whose layer, the layer)`.
pub(crate) fn crown_layers_at(view: &VoxelView<'_>, fv: &FloraView<'_>, cx: i64, cz: u32) -> Vec<(CrownOwner, StandLayer)> {
    let mut out = stand_crown_layers_at(view, fv, cx, cz);
    field_crown_layers_at(view, fv, cx, cz, &mut out);
    out
}

/// The stands' part of [`crown_layers_at`]: every foliage-bearing layer holding foliage of a
/// stand whose disc covers column `(cx, cz)`, in its order. Alone for a reader only a stand
/// can answer (a stand's fruit: a field cell's cover hangs none, GC-FAUNA).
fn stand_crown_layers_at(view: &VoxelView<'_>, fv: &FloraView<'_>, cx: i64, cz: u32) -> Vec<(CrownOwner, StandLayer)> {
    let c = view.config;
    let wx = wrap(cx, c.width);
    let mut out = Vec::new();
    let mut consider = |stand: &cubarium_voxel_flora::Stand| {
        if !(stand.foliage > 0.0) {
            return;
        }
        let dz = c.wrap().dz(i64::from(stand.site.z), i64::from(cz));
        let mut dx = wx - i64::from(stand.site.x);
        let w = i64::from(c.width);
        dx = dx.rem_euclid(w);
        if dx > w / 2 {
            dx -= w;
        }
        for layer in fv.profile_layers(stand) {
            if !layer.kind.bears_foliage() || !(layer.stock > 0.0) {
                continue;
            }
            if ((dx * dx + dz * dz) as f64) <= layer.radius_v * layer.radius_v {
                out.push((CrownOwner::Stand(stand.site, stand.place), layer));
            }
        }
    };
    match fv.stands_near(wx, cz, c.width, c.depth) {
        Some(near) => {
            for i in near {
                consider(&fv.stands[i as usize]);
            }
        }
        None => {
            for s in fv.stands {
                consider(s);
            }
        }
    }
    out
}

/// The field's part of [`crown_layers_at`], appended to `out`.
fn field_crown_layers_at(view: &VoxelView<'_>, fv: &FloraView<'_>, cx: i64, cz: u32, out: &mut Vec<(CrownOwner, StandLayer)>) {
    let c = view.config;
    let wx = wrap(cx, c.width);
    let (w, d) = (i64::from(c.width), i64::from(c.depth));
    crate::body::each_field_cell_near_column(fv, c.width, c.depth, wx, cz, |cell| {
        let (sx, sz) = (i64::from(cell.site.x), i64::from(cell.site.z));
        for s in cell.stocks.iter().filter(|s| s.foliage > 0.0) {
            for layer in cubarium_voxel_flora::stock_layers(fv.config, cell.site, cell.faces, s) {
                if !layer.kind.bears_foliage() || !(layer.stock > 0.0) {
                    continue;
                }
                let r = layer.radius_v.max(0.0);
                if crate::body::disc_covers(sx, sz, r.floor() as i64, r * r, w, d, wx, cz) {
                    out.push((CrownOwner::Field { site: cell.site, species: s.species }, layer));
                }
            }
        }
        true
    });
}

/// Whether the cell holding the body's middle is inside a crown's foliage layer.
pub(crate) fn inside_foliage(view: &VoxelView<'_>, fv: &FloraView<'_>, shape: Shape, x: f64, z: f64, base: f64) -> bool {
    let v = view.config.voxel_m;
    let Some(cz) = row_of(view.config, z) else {
        return false;
    };
    let row = ((base + 0.5 * shape.h) / v).floor() as i64;
    crown_layers_at(view, fv, (x / v).floor() as i64, cz)
        .iter()
        .any(|(_, l)| l.cell == row)
}

pub(crate) fn foliage_layer_index(layer: &StandLayer) -> u8 {
    layer.foliage_index.unwrap_or(0) as u8
}

/// The layer a stand anchor names, now, that `at` accepts: `None` when the stand or the
/// layer is gone or holds no foliage.
///
/// A face may hold two stands (`FaceLayer`: a plant over an understorey plant or a fungus),
/// and the anchor names the face and the layer's foliage index, not which of them: every
/// stand's layer of that index is tried, so a perch on a lone glowcap still finds its cap
/// and one on an understorey crown finds that crown, not the top plant's layer of the same
/// index (BW-LOOP-2: a bellwing on a velvetpad under a lanternberry failed its hold every
/// tick, the lanternberry's layer 0 three cells higher, and paid a takeoff back onto it).
fn anchored_layer(fv: &FloraView<'_>, site: Site, layer: u8, at: impl Fn(&StandLayer) -> bool) -> Option<StandLayer> {
    fv.stands_on(site).iter().find_map(|stand| {
        fv.profile_layers(stand)
            .into_iter()
            .find(|l| l.foliage_index == Some(usize::from(layer)) && l.stock > 0.0 && at(l))
    })
}

/// The layer a field anchor names, now (GC-PERCH): `None` when the cell, the species' cover
/// on it or the layer is gone or holds no foliage.
fn anchored_field_layer(fv: &FloraView<'_>, site: Site, species: cubarium_voxel_flora::Species, layer: u8) -> Option<StandLayer> {
    let cell = fv.field.cell_at(site)?;
    let s = cell.stock(species).filter(|s| s.foliage > 0.0)?;
    cubarium_voxel_flora::stock_layers(fv.config, cell.site, cell.faces, s)
        .find(|l| l.foliage_index == Some(usize::from(layer)) && l.stock > 0.0)
}

/// Whether a perched body's perch still holds it (§3.4): the face is still a support face
/// under no more standing water than `puddle_m` (the body stands on the water's top: the
/// caller follows it); the stand's layer still holds foliage at the height the body is
/// perched at; the vine still covers its face; the overhang is still solid.
pub(crate) fn perch_holds(view: &VoxelView<'_>, fv: &FloraView<'_>, a: &Animal, shape: Shape, puddle_m: f64) -> bool {
    let v = view.config.voxel_m;
    let Some(perch) = a.mobility.perch else {
        return false;
    };
    let y = a.pose.y_m;
    match perch.anchor {
        PerchAnchor::Face(site) => {
            view.is_support(i64::from(site.x), site.y, site.z)
                && view.standing_depth_m(i64::from(site.x), site.y, site.z) <= puddle_m
        }
        PerchAnchor::Stand { .. } | PerchAnchor::Field { .. } => {
            // The body is at the layer's underside (hanging) or its top.
            let at = |l: &StandLayer| match perch.kind {
                PerchKind::Underside => ((l.cell as f64 * v) - shape.h - y).abs() <= PERCH_SLACK_M,
                _ => (((l.cell + 1) as f64 * v) - y).abs() <= PERCH_SLACK_M,
            };
            match perch.anchor {
                PerchAnchor::Stand { site, layer } => anchored_layer(fv, site, layer, at).is_some(),
                PerchAnchor::Field { site, species, layer } => anchored_field_layer(fv, site, species, layer).is_some_and(|l| at(&l)),
                _ => false,
            }
        }
        PerchAnchor::Vine(face) => fv.cover.face(face).is_some(),
        PerchAnchor::Rock { x, y: ry, z } => {
            ry < view.config.height
                && z < view.config.depth
                && view.is_solid(i64::from(x), ry, z)
        }
    }
}

/// **Room for a flyer on a face** (F1, founding and `IntroduceFounder*`): its disc fits on
/// the top of the support face `site` (centred on the face), with at least `headroom_m`
/// clear over its top across the disc.
pub fn flyer_fits_on_face(view: &VoxelView<'_>, phys: &FounderPhysiology, body: f64, site: Site, headroom_m: f64) -> bool {
    let Some(flight) = phys.flight else {
        return false;
    };
    let v = view.config.voxel_m;
    let shape = Shape::of(phys, &flight, body);
    let (x, z, y) = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v, surface_m(site.y, v));
    !blocked(view, shape, x, z, y) && overhead_clear(view, shape, x, z, y, headroom_m) >= headroom_m
}

/// Put a flyer perched on the top of the support face `site` (an introduced or a newborn
/// body).
pub(crate) fn perch_on_face(a: &mut Animal, site: Site) {
    a.mobility.mode = MobilityMode::Perched;
    a.mobility.perch = Some(Perch {
        kind: PerchKind::Face,
        anchor: PerchAnchor::Face(site),
    });
    a.mobility.falling = false;
    a.mobility.climb = None;
}

/// Where a flyer may be put at `pose` ([`crate::Command::IntroduceAloft`]): the support
/// face below and, when its base rests on a floor, the face perch it is on. `None` for a
/// pose outside the world, a body overlapping solid or water, no support below, or a base
/// above the ceiling.
pub(crate) fn placement(
    view: &VoxelView<'_>,
    phys: &FounderPhysiology,
    flight: &Flight,
    body: f64,
    pose: &crate::Pose,
) -> Option<(Site, Option<Perch>)> {
    if !pose.is_finite() || !pose.y_m.is_finite() {
        return None;
    }
    let shape = Shape::of(phys, flight, body);
    if blocked(view, shape, pose.x, pose.z, pose.y_m) {
        return None;
    }
    let site = support_below(view, pose.x, pose.z, pose.y_m)?;
    if pose.y_m > surface_m(site.y, view.config.voxel_m) + flight.band_max_m + EPS {
        return None;
    }
    let floor = floor_under(view, shape, pose.x, pose.z, pose.y_m);
    let puddle = phys.drown_depth_m(&phys.body_at(body));
    let perch = match floor {
        Some((top, face, water)) if (pose.y_m - top).abs() <= EPS && water <= puddle => Some(Perch {
            kind: PerchKind::Face,
            anchor: PerchAnchor::Face(face),
        }),
        _ => None,
    };
    Some((site, perch))
}

/// **A flyer clinging to a vine-covered wall face** (VINE-C, the vine nest): the pose of a
/// body holding `body` of structure pressed against `face` — its disc's edge half a cling
/// gap off the wall at the face's middle, facing it, its middle at the face's row (else its
/// base at the row's foot or its top at the row's head, whichever fits first) — and the
/// support face below it. `None` for an underside face, a face whose front cell is solid or
/// out of the world, or no pose that fits ([`placement`]).
pub(crate) fn vine_cling(
    view: &VoxelView<'_>,
    phys: &FounderPhysiology,
    flight: &Flight,
    body: f64,
    face: VineFace,
) -> Option<(crate::Pose, Site)> {
    let c = view.config;
    let v = c.voxel_m;
    let shape = Shape::of(phys, flight, body);
    // Into the wall from the front, as (dx, dz).
    let (ix, iz) = match face.dir {
        FaceDir::NegX => (1.0, 0.0),
        FaceDir::PosX => (-1.0, 0.0),
        FaceDir::NegZ => (0.0, 1.0),
        FaceDir::PosZ => (0.0, -1.0),
        FaceDir::Down => return None,
    };
    let (cx, cz) = ((f64::from(face.x) + 0.5) * v, (f64::from(face.z) + 0.5) * v);
    // The wall's plane is half a voxel from the cell's centre; the body stands off it.
    let off = 0.5 * v + shape.r + 0.5 * CLING_M;
    let (x, z) = ((cx - ix * off).rem_euclid(f64::from(c.width) * v), cz - iz * off);
    // Across a torus's seam in z; off a ring's front or back there is no room.
    let z = if c.topology.wraps_z() {
        c.wrap_m().canon(x, z)?.1
    } else if z >= 0.0 && z < f64::from(c.depth) * v {
        z
    } else {
        return None;
    };
    let row = f64::from(face.y) * v;
    let heading = ix.atan2(iz);
    for y in [row + 0.5 * (v - shape.h), row, row + v - shape.h] {
        let pose = crate::Pose { x, z, heading_rad: heading, y_m: y.max(0.0) };
        if let Some((site, _)) = placement(view, phys, flight, body, &pose) {
            return Some((pose, site));
        }
    }
    None
}

/// One tick of air motion: what moved and what it landed on.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Moved {
    /// Horizontal distance covered, metres.
    pub distance_m: f64,
    /// Height gained (positive) or lost, metres.
    pub rise_m: f64,
    /// A horizontal move the air refused part of.
    pub blocked: bool,
    /// The perch it came to rest on.
    pub landed: Option<Perch>,
    /// BW-STUCK: a descent that ended on water deeper than the body stands in (no perch):
    /// it hovers on the surface, so a drop is over.
    pub on_water: bool,
}

/// **Water rising under a flyer on its surface carries it up** (BW-STUCK): standing water
/// over its disc whose surface rose above its base since the last tick lifts the base to
/// the surface (under any roof), as a body hovering on it would be — buoyed, paying
/// nothing. Held under the newly risen surface, every horizontal step of
/// [`move_through_air`] was refused as entering water: a flyer on a pond filling in the
/// rain could not move at all (LIVE-CHECK branch s5, body 176: 0.03 m in 3 sim-min). Not
/// for a glide, whose path is its own.
pub(crate) fn float_on_water(view: &VoxelView<'_>, shape: Shape, pose: &mut crate::Pose) {
    let v = view.config.voxel_m;
    if let Some((top, _, water)) = floor_under(view, shape, pose.x, pose.z, pose.y_m)
        && water > 0.0
        && top > pose.y_m
    {
        let room = roof_over(view, shape, pose.x, pose.z, pose.y_m + shape.h, top - pose.y_m + v)
            .map_or(f64::INFINITY, |(bottom, _)| bottom - shape.h);
        pose.y_m = top.min(room).max(pose.y_m);
    }
}

/// **The nearest pose clear of the rock** for a flyer of `body` at `pose`: `pose` itself when
/// a flyer may be put there ([`placement`]), else the nearest such pose no further than its
/// radius and a voxel (`down`: above or below; else none lower), on a quarter-voxel lattice
/// (nearest first; ties level or up before down, then the least rise, then by x and z), else
/// `None`. The bound is the body's own size and the grid's, not a tuned number.
///
/// STILL-REST: an adult emerged at its host's centre over the stem, or on the ground at the
/// root of a host with no crown left, with no check that it fits there: its disc reached into
/// the higher ground beside a slope's foot (or past the world's edge), and the air refuses
/// every move from such a pose ([`move_through_air`]); five bellwings flew in place from
/// emergence until they starved. Emergence takes this pose, none lower
/// ([`crate::larva`]); STILL-REST-2: a flyer already in the rock is moved to it, above or
/// below ([`free_from_rock`]).
pub(crate) fn clear_pose(view: &VoxelView<'_>, phys: &FounderPhysiology, flight: &Flight, body: f64, pose: crate::Pose, down: bool) -> Option<crate::Pose> {
    let fits = |p: &crate::Pose| placement(view, phys, flight, body, p).is_some();
    if fits(&pose) {
        return Some(pose);
    }
    let v = view.config.voxel_m;
    let q = 0.25 * v;
    let reach = Shape::of(phys, flight, body).r + v;
    let n = (reach / q).floor() as i64;
    let mut steps: Vec<(i64, i64, i64)> = Vec::new();
    for dy in if down { -n } else { 0 }..=n {
        for dx in -n..=n {
            for dz in -n..=n {
                if (dx * dx + dy * dy + dz * dz) as f64 * q * q <= reach * reach + EPS {
                    steps.push((dy, dx, dz));
                }
            }
        }
    }
    steps.sort_by_key(|&(dy, dx, dz)| (dx * dx + dy * dy + dz * dz, dy < 0, dy.abs(), dx, dz));
    let c = view.config;
    let width_m = f64::from(c.width) * v;
    steps
        .into_iter()
        .filter_map(|(dy, dx, dz)| {
            let (x, z) = ((pose.x + dx as f64 * q).rem_euclid(width_m), pose.z + dz as f64 * q);
            // Across a torus's seam in z; off a strip's front or back it does not fit.
            let (x, z) = if c.topology.wraps_z() { c.wrap_m().canon(x, z)? } else { (x, z) };
            Some(crate::Pose { x, z, y_m: pose.y_m + dy as f64 * q, ..pose })
        })
        .find(|p| fits(p))
}

/// **A flyer in the rock is put clear of it** (STILL-REST-2): a flyer aloft whose body
/// overlaps solid, water it is under, or the world's edge ([`blocked`]) moves to the nearest
/// pose a flyer may be put at ([`clear_pose`], above or below), as [`float_on_water`] lifts a
/// body the water rose over. From a blocked pose [`move_through_air`] refused every
/// horizontal step, whatever put it there: five bellwings emerged into the rock flew in place
/// until they starved (fork-noise s2, m411). With no such pose within its radius and a voxel
/// it stays where it is (the air as before) and is tried again next tick. A clear pose is
/// left alone. Whether it moved.
pub(crate) fn free_from_rock(view: &VoxelView<'_>, phys: &FounderPhysiology, flight: &Flight, body: f64, pose: &mut crate::Pose) -> bool {
    let shape = Shape::of(phys, flight, body);
    if !blocked(view, shape, pose.x, pose.z, pose.y_m) {
        return false;
    }
    match clear_pose(view, phys, flight, body, *pose, true) {
        Some(p) => {
            *pose = p;
            true
        }
        None => false,
    }
}

/// Move a flyer's pose through the air (§3.2): turn, then `distance` along its heading in
/// bounded sub-steps (sliding along a blocking wall, never into it, never over the
/// ceiling of the column it moves over), then `dy` up or down against the floor, the
/// roof, the ceiling and the crowns. A descent onto a crown layer's top, a floor or a
/// covered wall face, and a climb into an underside, end on a perch.
#[allow(clippy::too_many_arguments)]
pub(crate) fn move_through_air(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    shape: Shape,
    band_max_m: f64,
    puddle_m: f64,
    pose: &mut crate::Pose,
    distance: f64,
    dy: f64,
) -> Moved {
    let c = view.config;
    let v = c.voxel_m;
    let mut out = Moved::default();
    let ok = |x: f64, z: f64, y: f64| -> bool {
        if blocked(view, shape, x, z, y) {
            return false;
        }
        match support_below(view, x, z, y) {
            Some(s) => y <= surface_m(s.y, v) + band_max_m + EPS,
            None => false,
        }
    };

    // Horizontal, in sub-steps of at most a quarter voxel.
    if distance > 0.0 {
        let (fx, fz) = pose.forward();
        let n = ((distance / (0.25 * v)).ceil() as usize).max(1);
        let step = distance / n as f64;
        for _ in 0..n {
            let (x0, z0) = (pose.x, pose.z);
            let (tx, tz) = (x0 + fx * step, z0 + fz * step);
            if ok(tx, tz, pose.y_m) {
                pose.x = tx;
                pose.z = tz;
            } else {
                out.blocked = true;
                // Slide along the wall: each axis alone, else the furthest fraction of the
                // sub-step that fits.
                if fx != 0.0 && ok(tx, z0, pose.y_m) {
                    pose.x = tx;
                } else if fz != 0.0 && ok(x0, tz, pose.y_m) {
                    pose.z = tz;
                } else {
                    let (mut lo, mut hi) = (0.0f64, 1.0f64);
                    for _ in 0..24 {
                        let mid = 0.5 * (lo + hi);
                        if ok(x0 + fx * step * mid, z0 + fz * step * mid, pose.y_m) {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    pose.x = x0 + fx * step * lo;
                    pose.z = z0 + fz * step * lo;
                }
            }
            let (dx, dz) = (pose.x - x0, pose.z - z0);
            out.distance_m += (dx * dx + dz * dz).sqrt();
        }
        pose.x = pose.x.rem_euclid(f64::from(c.width) * v);
        // WRAP-FAUNA: across a torus's z seam as across x (a ring's walls held it inside).
        let zm = c.wrap_m().z_m;
        if zm > 0.0 {
            pose.z = c.wrap_m().canon(pose.x, pose.z).map_or(pose.z, |p| p.1);
            debug_assert!((0.0..zm).contains(&pose.z), "a flyer's z on the torus");
        }
    }

    let y0 = pose.y_m;
    let cz = (pose.z / v).floor().clamp(0.0, f64::from(c.depth) - 1.0) as u32;
    let cx = (pose.x / v).floor() as i64;
    if dy < 0.0 {
        let floor = floor_under(view, shape, pose.x, pose.z, y0);
        let floor_h = floor.map_or(0.0, |f| f.0);
        let mut y = (y0 + dy).max(floor_h);
        // The first leafy layer top crossed on the way down, at the centre's column.
        let crown = crown_layers_at(view, fv, cx, cz)
            .into_iter()
            .map(|(owner, l)| ((l.cell + 1) as f64 * v, owner, l))
            .filter(|&(top, _, _)| top <= y0 + EPS && top > y + EPS && top >= floor_h - EPS)
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((top, owner, l)) = crown {
            y = top;
            out.landed = Some(Perch {
                kind: PerchKind::CrownTop,
                anchor: owner.anchor(&l),
            });
        } else if let Some((top, face, water)) = floor {
            // A face under no more water than a puddle the body stands in is a landing;
            // deeper water is not (it hovers on the surface).
            if y <= top + EPS && water <= puddle_m {
                y = top;
                out.landed = Some(Perch {
                    kind: PerchKind::Face,
                    anchor: PerchAnchor::Face(face),
                });
            } else if y <= top + EPS {
                out.on_water = true;
            }
        }
        if out.landed.is_none() {
            if let Some(face) = vine_contact(view, fv, shape, pose.x, pose.z, y) {
                out.landed = Some(Perch {
                    kind: PerchKind::VineFace,
                    anchor: PerchAnchor::Vine(face),
                });
                out.on_water = false;
            }
        }
        pose.y_m = y;
    } else if dy > 0.0 {
        let site = support_below(view, pose.x, pose.z, y0);
        // S3b: never over the world's top (a body above it is blocked everywhere).
        let top = f64::from(c.height) * v - shape.h;
        let ceiling = site.map_or(y0, |s| surface_m(s.y, v) + band_max_m).min(top).max(y0);
        let top0 = y0 + shape.h;
        let mut y = (y0 + dy).min(ceiling);
        let roof = roof_over(view, shape, pose.x, pose.z, top0, dy + shape.h + v);
        if let Some((bottom, _)) = roof {
            y = y.min(bottom - shape.h).max(y0);
        }
        let crown = crown_layers_at(view, fv, cx, cz)
            .into_iter()
            .map(|(owner, l)| (l.cell as f64 * v, owner, l))
            .filter(|&(bottom, _, _)| bottom >= top0 - EPS && bottom < y + shape.h - EPS)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((bottom, owner, l)) = crown {
            y = bottom - shape.h;
            out.landed = Some(Perch {
                kind: PerchKind::Underside,
                anchor: owner.anchor(&l),
            });
        } else if let Some((bottom, (rx, ry, rz))) = roof {
            if y + shape.h >= bottom - EPS {
                y = bottom - shape.h;
                out.landed = Some(Perch {
                    kind: PerchKind::Underside,
                    anchor: PerchAnchor::Rock { x: rx, y: ry, z: rz },
                });
            }
        }
        pose.y_m = y;
    }
    out.rise_m = pose.y_m - y0;
    out
}

/// A latticevine-covered wall face the disc is pressed against (within [`CLING_M`]) at
/// the row of the body's middle.
pub(crate) fn vine_contact(view: &VoxelView<'_>, fv: &FloraView<'_>, shape: Shape, x: f64, z: f64, base: f64) -> Option<VineFace> {
    if fv.cover.face_count() == 0 {
        return None;
    }
    let c = view.config;
    let v = c.voxel_m;
    let row = ((base + 0.5 * shape.h) / v).floor() as i64;
    if row < 0 || row >= i64::from(c.height) {
        return None;
    }
    let (cx, cz) = ((x / v).floor() as i64, (z / v).floor() as i64);
    let reach = shape.r + CLING_M;
    let mut best: Option<(f64, VineFace)> = None;
    for (dx, dz, dir) in [
        (1i64, 0i64, FaceDir::NegX),
        (-1, 0, FaceDir::PosX),
        (0, 1, FaceDir::NegZ),
        (0, -1, FaceDir::PosZ),
    ] {
        let (sx, sz) = (cx + dx, cz + dz);
        let Some(wz) = c.wrap().z(sz) else {
            continue;
        };
        let wx = wrap(sx, c.width);
        if !view.is_solid(wx, row as u32, wz) {
            continue;
        }
        let gap = match dir {
            FaceDir::NegX => sx as f64 * v - x,
            FaceDir::PosX => x - (sx + 1) as f64 * v,
            FaceDir::NegZ => sz as f64 * v - z,
            _ => z - (sz + 1) as f64 * v,
        };
        if gap > reach || gap < 0.0 {
            continue;
        }
        let face = VineFace::new(wx as u32, row as u32, wz, dir);
        if fv.cover.face(face).is_some() && best.is_none_or(|(g, _)| gap < g) {
            best = Some((gap, face));
        }
    }
    best.map(|(_, f)| f)
}

/// The mouth's point: the body's middle.
pub(crate) fn mouth_point(a: &Animal, shape: Shape) -> (f64, f64, f64) {
    (a.pose.x, a.pose.y_m + 0.5 * shape.h, a.pose.z)
}

/// The eye: the body's centre column at `eye_m` over its base.
pub(crate) fn eye(a: &Animal, geometry: &crate::Body) -> (f64, f64, f64) {
    (a.pose.x, a.pose.y_m + geometry.eye_m, a.pose.z)
}

/// Distance from `p` to the box `[x0, x1] × [y0, y1] × [z0, z1]`.
fn box_distance(p: (f64, f64, f64), x: (f64, f64), y: (f64, f64), z: (f64, f64)) -> f64 {
    let d = |v: f64, (lo, hi): (f64, f64)| (lo - v).max(0.0).max(v - hi);
    let (dx, dy, dz) = (d(p.0, x), d(p.1, y), d(p.2, z));
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// One latticevine face a reach takes in ([`vine_faces_within`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct VineReach {
    pub face: VineFace,
    /// The distance from the reaching point to the face's square, metres.
    pub d: f64,
    /// What the caller's reading of the face gave.
    pub stock: f64,
}

/// **The latticevine faces within `reach` of `p`** (VINE-C, Wrysk 2026-10-09: option C, "bites
/// and pollination act over a body-sized patch, not one face"): every covered face whose
/// square lies within `reach` metres of `p` and that `front_of` is in front of, with what
/// `read` gives for it (`None` leaves the face out). Scanned over every cell the reach
/// covers, in metres, so the patch is the same area at any voxel size. Cells in `y`, `z`,
/// `x` order and the faces of a cell in [`FaceDir::ALL`] order.
pub(crate) fn vine_faces_within(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    p: (f64, f64, f64),
    front_of: (f64, f64, f64),
    reach: f64,
    mut read: impl FnMut(&cubarium_voxel_flora::CoveredFace) -> Option<f64>,
) -> Vec<VineReach> {
    let mut out = Vec::new();
    if fv.cover.face_count() == 0 || !(reach >= 0.0) || !reach.is_finite() {
        return out;
    }
    #[cfg(test)]
    sip_work::vine_scan();
    let c = view.config;
    let v = c.voxel_m;
    let lo = |q: f64| ((q - reach) / v).floor() as i64;
    let hi = |q: f64| ((q + reach) / v).floor() as i64;
    let (x0, x1) = (lo(p.0), hi(p.0).min(lo(p.0) + i64::from(c.width) - 1));
    // The rows: unwrapped and at most the depth of them on a torus, as the columns are;
    // inside a ring's walls.
    let (z0, z1) = rows_reached(c, lo(p.2), hi(p.2));
    for sy in lo(p.1).max(0)..=hi(p.1).min(i64::from(c.height) - 1) {
        for sz in z0..=z1 {
            let wz = c.wrap().z(sz).expect("a row inside the world") as i64;
            for sx in x0..=x1 {
                let wx = wrap(sx, c.width);
                #[cfg(test)]
                sip_work::vine_cell();
                if !view.is_solid(wx, sy as u32, wz as u32) {
                    continue;
                }
                let (bx, by, bz) = (sx as f64 * v, sy as f64 * v, sz as f64 * v);
                for dir in FaceDir::ALL {
                    // The face's square, and whether `front_of` is in front of its plane.
                    let (xr, yr, zr) = face_square(dir, (bx, by, bz), v);
                    let front = match dir {
                        FaceDir::NegX => front_of.0 < bx,
                        FaceDir::PosX => front_of.0 > bx + v,
                        FaceDir::NegZ => front_of.2 < bz,
                        FaceDir::PosZ => front_of.2 > bz + v,
                        FaceDir::Down => front_of.1 < by,
                    };
                    if !front {
                        continue;
                    }
                    let d = box_distance(p, xr, yr, zr);
                    if d > reach {
                        continue;
                    }
                    let face = VineFace::new(wx as u32, sy as u32, wz as u32, dir);
                    let Some(stock) = fv.cover.face(face).and_then(&mut read) else {
                        continue;
                    };
                    out.push(VineReach { face, d, stock });
                }
            }
        }
    }
    out
}

/// What a face holds of `phase`'s product, `None` unless it is in that phase holding some.
pub(crate) fn spur_held(cf: &cubarium_voxel_flora::CoveredFace, phase: SpurPhase) -> Option<f64> {
    let stock = match phase {
        SpurPhase::Flower => cf.nectar,
        SpurPhase::Fruit => cf.fruit,
        _ => return None,
    };
    (cf.spur == phase && stock > 0.0).then_some(stock)
}

/// The faces in `phase` holding product within `reach` of `p` (the mouth's patch).
pub(crate) fn vine_patch(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64, phase: SpurPhase) -> Vec<VineReach> {
    vine_faces_within(view, fv, p, p, reach, |cf| spur_held(cf, phase))
}

/// **The flowers of the blooms `faces` belong to** (POLLINATION, Wrysk 2026-10-22: one bloom
/// spans many faces and holds one pool): every face in flower holding nectar of each bloom
/// ([`cubarium_voxel_flora::Cover::bloom_of`]) any of
/// `faces` is in, with its nectar; each bloom once, in the order its first face comes in
/// `faces`. With every face its own bloom, the faces in `faces` that hold nectar.
pub(crate) fn bloom_flowers(fv: &FloraView<'_>, faces: impl IntoIterator<Item = VineFace>) -> Vec<(VineFace, f64)> {
    let mut seen: Vec<VineFace> = Vec::new();
    let mut out = Vec::new();
    for f in faces {
        let b = fv.cover.bloom_of(f);
        if seen.contains(&b) {
            continue;
        }
        seen.push(b);
        for slot in fv.cover.bloom_slots(f) {
            if let Some(cf) = fv.cover.in_slot(slot)
                && let Some(n) = spur_held(cf, SpurPhase::Flower)
            {
                out.push((cf.face, n));
            }
        }
    }
    out
}

/// The faces of `faces` one to a bloom (POLLINATION): the first of each, so a visit to them
/// is one visit per bloom ([`cubarium_voxel_flora::Flora::visit_face`] visits the whole bloom).
pub(crate) fn one_per_bloom(fv: &FloraView<'_>, faces: impl IntoIterator<Item = VineFace>) -> Vec<VineFace> {
    let mut seen: Vec<VineFace> = Vec::new();
    let mut out = Vec::new();
    for f in faces {
        let b = fv.cover.bloom_of(f);
        if !seen.contains(&b) {
            seen.push(b);
            out.push(f);
        }
    }
    out
}

/// The mouth's patch at a vine: `(the nearest face, its distance, the patch's whole stock)`.
/// The first face scanned wins a tie. In flower the stock is the whole pool of every bloom
/// the patch touches (POLLINATION, [`bloom_flowers`]).
fn vine_patch_stock(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64, phase: SpurPhase) -> Option<(VineFace, f64, f64)> {
    let patch = vine_patch(view, fv, p, reach, phase);
    let mut nearest: Option<&VineReach> = None;
    for r in &patch {
        if nearest.is_none_or(|n| r.d < n.d) {
            nearest = Some(r);
        }
    }
    let n = nearest?;
    let total = if phase == SpurPhase::Flower {
        bloom_flowers(fv, patch.iter().map(|r| r.face)).iter().map(|f| f.1).sum()
    } else {
        patch.iter().map(|r| r.stock).sum()
    };
    Some((n.face, n.d, total))
}

/// **The flowers one pollinator visit reaches** (VINE-C, Wrysk 2026-10-09: "one visit
/// pollinates every open vine flower within its body span"): the open flowers (in flower,
/// nectar or not) within `half_span` metres of the point where the mouth at `p` meets the
/// sipped face `at` — the patch of wall the wings brush — that `p` is in front of, plus every
/// face in `sipped` (the mouth touched those). Each face once.
pub(crate) fn pollinated_faces(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    p: (f64, f64, f64),
    at: VineFace,
    half_span: f64,
    sipped: &[VineFace],
) -> Vec<VineFace> {
    let mut out: Vec<VineFace> = sipped.to_vec();
    let c = view.config;
    let v = c.voxel_m;
    // Where the mouth meets the wall: the sipped face's point nearest the mouth, its cell's
    // `x` taken around the ring to the copy nearest the mouth.
    let ring = f64::from(c.width) * v;
    let mut bx = f64::from(at.x) * v;
    bx += ((p.0 - bx) / ring).round() * ring;
    // Its `z` likewise across a torus's seam.
    let bz = nearest_copy(f64::from(at.z) * v, p.2, c.wrap_m().z_m);
    let (xr, yr, zr) = face_square(at.dir, (bx, f64::from(at.y) * v, bz), v);
    let contact = (p.0.clamp(xr.0, xr.1), p.1.clamp(yr.0, yr.1), p.2.clamp(zr.0, zr.1));
    for r in vine_faces_within(view, fv, contact, p, half_span.max(0.0), |cf| (cf.spur == SpurPhase::Flower).then_some(0.0)) {
        if !out.contains(&r.face) {
            out.push(r.face);
        }
    }
    out
}

/// **How far a body's shape is from a covered face** (SEEDPORTER-POLLEN), metres, or `None`
/// when the body's middle is not in front of the face's plane (it can't touch it from
/// behind). The body is its collision cylinder: the footprint disc of radius `shape.r` at
/// `(pose.x, pose.z)`, from its base `pose.y_m` up `shape.h`. The face's cell `x` is taken
/// around the ring to the copy nearest the body. The cylinder and the face's square are both
/// a horizontal shape times a vertical range, so the gap is the horizontal gap (disc to the
/// square's footprint) and the vertical gap (the two ranges) put together.
pub(crate) fn body_face_gap(view: &VoxelView<'_>, pose: &crate::Pose, shape: Shape, face: VineFace) -> Option<f64> {
    let c = view.config;
    let v = c.voxel_m;
    let ring = f64::from(c.width) * v;
    let mut bx = f64::from(face.x) * v;
    bx += ((pose.x - bx) / ring).round() * ring;
    // Its `z` likewise across a torus's seam.
    let (by, bz) = (f64::from(face.y) * v, nearest_copy(f64::from(face.z) * v, pose.z, c.wrap_m().z_m));
    let mid = pose.y_m + 0.5 * shape.h;
    let front = match face.dir {
        FaceDir::NegX => pose.x < bx,
        FaceDir::PosX => pose.x > bx + v,
        FaceDir::NegZ => pose.z < bz,
        FaceDir::PosZ => pose.z > bz + v,
        FaceDir::Down => mid < by,
    };
    if !front {
        return None;
    }
    let (xr, yr, zr) = face_square(face.dir, (bx, by, bz), v);
    let d = |q: f64, (lo, hi): (f64, f64)| (lo - q).max(0.0).max(q - hi);
    let (dx, dz) = (d(pose.x, xr), d(pose.z, zr));
    let horizontal = ((dx * dx + dz * dz).sqrt() - shape.r).max(0.0);
    let vertical = (yr.0 - (pose.y_m + shape.h)).max(0.0).max(pose.y_m - yr.1);
    Some((horizontal * horizontal + vertical * vertical).sqrt())
}

/// **The covered faces a body touches** (SEEDPORTER-POLLEN): every covered face within
/// `touch` metres of the body's collision cylinder ([`body_face_gap`]) that `keep` accepts.
/// Scanned over only the cells that cylinder, grown by `touch`, covers — a few around the
/// body — in metres, so it is the same patch of wall at any voxel size.
pub(crate) fn vine_faces_touching(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    pose: &crate::Pose,
    shape: Shape,
    touch: f64,
    mut keep: impl FnMut(&cubarium_voxel_flora::CoveredFace) -> bool,
) -> Vec<VineFace> {
    let mut out = Vec::new();
    if fv.cover.face_count() == 0 || !(touch >= 0.0) || !touch.is_finite() {
        return out;
    }
    let c = view.config;
    let v = c.voxel_m;
    let grow = shape.r + touch;
    let cell = |q: f64| (q / v).floor() as i64;
    let (x0, x1) = (cell(pose.x - grow), cell(pose.x + grow).min(cell(pose.x - grow) + i64::from(c.width) - 1));
    let (z0, z1) = rows_reached(c, cell(pose.z - grow), cell(pose.z + grow));
    let (y0, y1) = (cell(pose.y_m - touch).max(0), cell(pose.y_m + shape.h + touch).min(i64::from(c.height) - 1));
    for sy in y0..=y1 {
        for sz in z0..=z1 {
            let wz = c.wrap().z(sz).expect("a row inside the world");
            for sx in x0..=x1 {
                let wx = wrap(sx, c.width);
                if !view.is_solid(wx, sy as u32, wz) {
                    continue;
                }
                for dir in FaceDir::ALL {
                    let face = VineFace::new(wx as u32, sy as u32, wz, dir);
                    if body_face_gap(view, pose, shape, face).is_some_and(|g| g <= touch)
                        && fv.cover.face(face).is_some_and(&mut keep)
                    {
                        out.push(face);
                    }
                }
            }
        }
    }
    out
}

/// **What a body that carries pollen pollinates as it moves** (SEEDPORTER-POLLEN, Wrysk
/// 2026-10-09: "seedporters should also polinate by moving accross them or around them"):
/// pollen brushes off the body onto the open vine flowers it touches.
///
/// - **Touching** is the body's collision cylinder within `touch` metres of the face
///   ([`vine_faces_touching`]); only open flowers (in flower, nectar or not) count.
/// - **A visit** is a flower the body touches now that it did not touch from `before` (its
///   pose a tick ago), while it carries pollen from a different flower (`carried`, the bloom
///   it last took pollen from, is another one). A body resting against the same flowers
///   touches nothing new, so it visits nothing tick after tick.
/// - **The pollen it carries on** is from the last flower it newly touched; with none and no
///   pollen yet, from the first open flower it touches.
///
/// `(the flowers visited, the bloom it now carries pollen from)`.
pub(crate) fn brushed_flowers(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    before: &crate::Pose,
    now: &crate::Pose,
    shape: Shape,
    touch: f64,
    carried: Option<Bloom>,
) -> (Vec<VineFace>, Option<Bloom>) {
    let touching = vine_faces_touching(view, fv, now, shape, touch, |cf| cf.spur == SpurPhase::Flower);
    // POLLINATION: pollen is carried from a bloom, not a face: faces of the bloom it came
    // from bring nothing new, and a bloom it newly touches is visited once.
    let mut visited = Vec::new();
    let mut carries = carried;
    for &f in &touching {
        if body_face_gap(view, before, shape, f).is_some_and(|g| g <= touch) {
            continue;
        }
        let bloom = Bloom::Vine(fv.cover.bloom_of(f));
        if carried.is_some_and(|b| b != bloom) {
            visited.push(f);
        }
        carries = Some(bloom);
    }
    if carries.is_none() {
        carries = touching.first().map(|&f| Bloom::Vine(fv.cover.bloom_of(f)));
    }
    (one_per_bloom(fv, visited), carries)
}

/// The square of the `dir` face of the cell whose low corner is `(bx, by, bz)`, as
/// `(x range, y range, z range)`; one range is a single value, the face's plane.
fn face_square(dir: FaceDir, (bx, by, bz): (f64, f64, f64), v: f64) -> ((f64, f64), (f64, f64), (f64, f64)) {
    match dir {
        FaceDir::NegX => ((bx, bx), (by, by + v), (bz, bz + v)),
        FaceDir::PosX => ((bx + v, bx + v), (by, by + v), (bz, bz + v)),
        FaceDir::NegZ => ((bx, bx + v), (by, by + v), (bz, bz)),
        FaceDir::PosZ => ((bx, bx + v), (by, by + v), (bz + v, bz + v)),
        FaceDir::Down => ((bx, bx + v), (by, by), (bz, bz + v)),
    }
}

/// The top foliage-bearing layer of a stand: its flower head, where a bloom is.
fn bloom_layer(fv: &FloraView<'_>, stand: &cubarium_voxel_flora::Stand) -> Option<StandLayer> {
    fv.profile_layers(stand)
        .into_iter()
        .filter(|l| l.kind.bears_foliage())
        .max_by_key(|l| l.cell)
}

/// **The nearest bloom within `reach` of `p`** (§3.7): a bloomcrown's flower head (its
/// top foliage layer) holding nectar, or a latticevine face in flower holding nectar and
/// facing `p`. `(the bloom, its nectar stock)`; a stand wins a tie.
pub(crate) fn bloom_in_reach(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64) -> Option<(Bloom, f64)> {
    sip_in_reach(view, fv, p, reach).map(|(b, n, _)| (b, n))
}

/// [`bloom_in_reach`] with the place on its face of the stand it found
/// (`FaceLayer::Plant` for a vine bloom): a face may hold a bloomcrown beneath its top plant
/// (`FaceLayer::Under`), and the sip takes from, and visits, the stand the mouth found.
/// STILL-REST-3: the sip looked up the face's top plant, so a bellwing at an understorey
/// bloomcrown's flowers under a springturf sward tasted nectar it could never take, and
/// hovered there sipping nothing until it starved.
pub(crate) fn sip_in_reach(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64) -> Option<(Bloom, f64, FaceLayer)> {
    sip_scan(view, fv, p, reach, bloom_candidates(view, fv, p, reach).as_deref()).found
}

/// **One sip search's reading of the plants** (BELLWING-T1): the bloom it found, as
/// [`sip_in_reach`] names it; the vine faces in flower holding nectar in the mouth's reach
/// (the patch, [`vine_patch`]); and, when the patch is not empty, the flowers of every bloom it
/// touches ([`bloom_flowers`]). Read once, it serves the winner, the sip's withdrawal (the
/// flowers) and a planned sip's guard (the patch's blooms): the search read the patch up to
/// three times.
pub(crate) struct SipScan {
    pub found: Option<(Bloom, f64, FaceLayer)>,
    pub patch: Vec<VineReach>,
    pub flowers: Vec<(VineFace, f64)>,
}

/// [`SipScan`] at the mouth's point `p` among `candidates` (stand indices in ascending order,
/// [`bloom_candidates`]), or every stand when the reach index is missing (`None`).
pub(crate) fn sip_scan(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64, candidates: Option<&[u32]>) -> SipScan {
    match candidates {
        Some(near) => sip_among(view, fv, p, reach, near.iter().map(|&i| &fv.stands[i as usize])),
        None => sip_among(view, fv, p, reach, fv.stands.iter()),
    }
}

/// The columns [`bloom_candidates`] reads: `(x0, x1)` unwrapped, at most the width of them,
/// and the rows `(z0, z1)` ([`rows_reached`]).
pub(crate) fn candidate_span(c: &cubarium_voxel::Config, p: (f64, f64, f64), reach: f64) -> ((i64, i64), (i64, i64)) {
    let v = c.voxel_m;
    // Include the cell just below an exact lower boundary: touching its upper face is
    // within reach too. The upper boundary already includes its touching cell.
    let x0 = ((p.0 - reach) / v).ceil() as i64 - 1;
    let x1 = ((p.0 + reach) / v).floor() as i64;
    let rows = rows_reached(c, ((p.2 - reach) / v).ceil() as i64 - 1, ((p.2 + reach) / v).floor() as i64);
    ((x0, x1.min(x0 + i64::from(c.width) - 1)), rows)
}

/// Every crown touching a column the mouth could reach. Keep the original stand order
/// so equal-distance flowers still resolve the same way. A hand-built/unindexed view
/// falls back to the complete scan.
pub(crate) fn bloom_candidates(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64) -> Option<Vec<u32>> {
    let c = view.config;
    let ((x0, x1), (z0, z1)) = candidate_span(c, p, reach);
    let mut near = Vec::new();
    for z in z0..=z1 {
        let z = c.wrap().z(z).expect("a row inside the world");
        for x in x0..=x1 {
            #[cfg(test)]
            sip_work::column();
            near.extend(fv.stands_near(wrap(x, c.width), z, c.width, c.depth)?);
        }
    }
    near.sort_unstable();
    near.dedup();
    Some(near)
}

#[cfg(test)]
pub(crate) fn bloom_in_reach_scan(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64) -> Option<(Bloom, f64)> {
    sip_among(view, fv, p, reach, fv.stands.iter()).found.map(|(b, n, _)| (b, n))
}

/// BELLWING-T1: the sip search's work, on this thread (tests only): reach-index columns
/// looked up, vine patch scans and the cells they visited.
#[cfg(test)]
pub(crate) mod sip_work {
    use std::cell::Cell;

    thread_local! {
        static WORK: Cell<(u64, u64, u64)> = const { Cell::new((0, 0, 0)) };
    }

    pub(crate) fn column() {
        WORK.with(|w| {
            let (a, b, c) = w.get();
            w.set((a + 1, b, c));
        });
    }

    pub(crate) fn vine_scan() {
        WORK.with(|w| {
            let (a, b, c) = w.get();
            w.set((a, b + 1, c));
        });
    }

    pub(crate) fn vine_cell() {
        WORK.with(|w| {
            let (a, b, c) = w.get();
            w.set((a, b, c + 1));
        });
    }

    /// `(columns, vine scans, vine cells)` since the last call.
    pub(crate) fn take() -> (u64, u64, u64) {
        WORK.with(|w| w.replace((0, 0, 0)))
    }
}

/// The search before BELLWING-T1 (tests only, the oracle the planned search is held to): the
/// stands among `stands`, then the patch read for its stock.
#[cfg(test)]
pub(crate) fn sip_in_reach_unfused(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64) -> Option<(Bloom, f64, FaceLayer)> {
    match bloom_candidates(view, fv, p, reach) {
        Some(near) => bloom_in_reach_among_unfused(view, fv, p, reach, near.into_iter().map(|i| &fv.stands[i as usize])),
        None => bloom_in_reach_among_unfused(view, fv, p, reach, fv.stands.iter()),
    }
}

#[cfg(test)]
fn bloom_in_reach_among_unfused<'a>(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64, stands: impl Iterator<Item = &'a cubarium_voxel_flora::Stand>) -> Option<(Bloom, f64, FaceLayer)> {
    let mut best = best_stand(view, fv, p, reach, stands);
    // VINE-C (Wrysk 2026-10-09, option C): a mouth at a vine takes in every face in reach,
    // so the stock it reads is their sum, named by the nearest.
    if let Some((face, d, total)) = vine_patch_stock(view, fv, p, reach, SpurPhase::Flower) {
        if best.as_ref().is_none_or(|b| d < b.0) {
            best = Some((d, Bloom::Vine(face), total, FaceLayer::Plant));
        }
    }
    best.map(|(_, b, n, place)| (b, n, place))
}

/// The nearest nectar-holding crown cell among `stands` within `reach` of `p`: `(its
/// distance, the bloom, its nectar, its place)`; the first in `stands` wins a tie.
fn best_stand<'a>(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64, stands: impl Iterator<Item = &'a cubarium_voxel_flora::Stand>) -> Option<(f64, Bloom, f64, FaceLayer)> {
    let c = view.config;
    let v = c.voxel_m;
    let wrap_m = c.wrap_m();
    let mut best: Option<(f64, Bloom, f64, FaceLayer)> = None;
    for stand in stands.filter(|s| s.nectar > 0.0) {
        let sx = (f64::from(stand.site.x) + 0.5) * v;
        let sz = (f64::from(stand.site.z) + 0.5) * v;
        let (dx, dz) = wrap_m.delta((p.0, p.2), (sx, sz));
        let Some(layer) = bloom_layer(fv, stand) else {
            continue;
        };
        let span = layer.radius_v.floor() as i64;
        let r2 = layer.radius_v * layer.radius_v;
        let y = (layer.cell as f64 * v, (layer.cell + 1) as f64 * v);
        // The stand's column centre in `p`'s unwrapped frame.
        let (ox, oz) = (p.0 + dx - 0.5 * v, p.2 + dz - 0.5 * v);
        for ddz in -span..=span {
            for ddx in -span..=span {
                if ((ddx * ddx + ddz * ddz) as f64) > r2 {
                    continue;
                }
                if c.wrap().z(i64::from(stand.site.z) + ddz).is_none() {
                    continue;
                }
                let bx = ox + ddx as f64 * v;
                let bz = oz + ddz as f64 * v;
                let d = box_distance(p, (bx, bx + v), y, (bz, bz + v));
                if d <= reach && best.as_ref().is_none_or(|b| d < b.0) {
                    best = Some((d, Bloom::Stand(stand.site), stand.nectar, stand.place));
                }
            }
        }
    }
    best
}

/// [`SipScan`] among `stands`: the nearest crown cell ([`best_stand`]), then the patch, read
/// once (as [`vine_patch_stock`] reads it: the nearest face, the first scanned winning a tie,
/// and the whole pool of every bloom the patch touches, summed in [`bloom_flowers`]' order).
fn sip_among<'a>(view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64, stands: impl Iterator<Item = &'a cubarium_voxel_flora::Stand>) -> SipScan {
    let mut best = best_stand(view, fv, p, reach, stands);
    // VINE-C (Wrysk 2026-10-09, option C): a mouth at a vine takes in every face in reach,
    // so the stock it reads is their sum, named by the nearest.
    let patch = vine_patch(view, fv, p, reach, SpurPhase::Flower);
    let mut nearest: Option<(VineFace, f64)> = None;
    for r in &patch {
        if nearest.is_none_or(|n| r.d < n.1) {
            nearest = Some((r.face, r.d));
        }
    }
    let mut flowers = Vec::new();
    if let Some((face, d)) = nearest {
        flowers = bloom_flowers(fv, patch.iter().map(|r| r.face));
        let total: f64 = flowers.iter().map(|f| f.1).sum();
        if best.as_ref().is_none_or(|b| d < b.0) {
            best = Some((d, Bloom::Vine(face), total, FaceLayer::Plant));
        }
    }
    SipScan { found: best.map(|(_, b, n, place)| (b, n, place)), patch, flowers }
}

/// Every nectar-holding stand's flower head as a fan reads it, `(x, z, cell layer,
/// radius²)` in voxels: read once per fan rather than once per ray. Bucketed by block
/// (FAUNA-MAPS M2, [`BloomBlocks`]) when built for a stage, so a ray's hit tests only the
/// heads that reach its block.
#[derive(Clone, Debug)]
pub(crate) struct Blooms(Vec<(i64, i64, i64, f64)>, Option<BloomBlocks>);

/// FAUNA-FLOOR: the stage's blooms kept across ticks ([`bloom_cache`]).
#[path = "bloom_cache.rs"]
mod bloom_cache;
pub(crate) use bloom_cache::BloomCache;
#[cfg(test)]
pub(crate) use bloom_cache::{patch_off as bloom_patch_off, with_patch_off as with_bloom_patch_off};

/// One stand's head as a fan reads it, `(x, z, cell layer, radius²)` in voxels: its top
/// foliage layer, when it holds nectar ([`Blooms::of`]'s entry for it).
fn bloom_entry(fv: &FloraView<'_>, s: &cubarium_voxel_flora::Stand) -> Option<(i64, i64, i64, f64)> {
    if !(s.nectar > 0.0) {
        return None;
    }
    bloom_layer(fv, s).map(|l| (i64::from(s.site.x), i64::from(s.site.z), l.cell, l.radius_v * l.radius_v))
}

/// **The blooms by block** (FAUNA-MAPS M2, `fauna.maps.bloom_block_m`): per block of `side`
/// columns, the heads whose disc box reaches it (CSR), and the heads too wide to bucket. The
/// hit test reads the same predicate over a superset of the heads that can satisfy it, so its
/// answer is the scan's (oracle row `bloom_hit`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BloomBlocks {
    side: i64,
    nbx: usize,
    start: Vec<u32>,
    heads: Vec<u32>,
    wide: Vec<u32>,
}

impl BloomBlocks {
    fn of(view: &VoxelView<'_>, list: &[(i64, i64, i64, f64)], block_m: f64) -> Option<BloomBlocks> {
        let c = view.config;
        let (w, d) = (i64::from(c.width), i64::from(c.depth));
        if w <= 0 || d <= 0 {
            return None;
        }
        let side = if block_m.is_finite() && block_m > 0.0 {
            ((block_m / c.voxel_m).round() as i64).clamp(1, w.max(d))
        } else {
            1
        };
        let (nbx, nbz) = (((w + side - 1) / side) as usize, ((d + side - 1) / side) as usize);
        let wrap_z = c.topology.wraps_z();
        // The blocks an axis span `centre ± reach` touches, `None` for all of them.
        let blocks = |centre: i64, reach: i64, n: i64, wraps: bool, out: &mut Vec<usize>| -> bool {
            out.clear();
            if 2 * reach + 1 >= n {
                if wraps {
                    return false;
                }
            }
            let (lo, hi) = if wraps { (centre - reach, centre + reach) } else { ((centre - reach).max(0), (centre + reach).min(n - 1)) };
            let mut col = lo;
            while col <= hi {
                let b = (col.rem_euclid(n) / side) as usize;
                if out.last() != Some(&b) && !out.contains(&b) {
                    out.push(b);
                }
                col += 1;
            }
            true
        };
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        let mut wide = Vec::new();
        let (mut xs, mut zs) = (Vec::new(), Vec::new());
        for (k, &(sx, sz, _, r2)) in list.iter().enumerate() {
            // No column satisfies `d² ≤ r²` for a negative or NaN radius².
            if !(r2 >= 0.0) {
                continue;
            }
            if !r2.is_finite() {
                wide.push(k as u32);
                continue;
            }
            // Every offset `|dx|, |dz| ≤ √r²` lies within one more than its floor.
            let reach = (r2.sqrt().floor() as i64).saturating_add(1);
            let all_x = !blocks(sx, reach, w, true, &mut xs);
            let all_z = !blocks(sz, reach, d, wrap_z, &mut zs);
            if all_x && all_z {
                wide.push(k as u32);
                continue;
            }
            if all_x {
                xs = (0..nbx).collect();
            }
            if all_z {
                zs = (0..nbz).collect();
            }
            for &bz in &zs {
                for &bx in &xs {
                    pairs.push(((bz * nbx + bx) as u32, k as u32));
                }
            }
        }
        let mut start = vec![0u32; nbx * nbz + 1];
        for &(b, _) in &pairs {
            start[b as usize + 1] += 1;
        }
        for b in 0..nbx * nbz {
            start[b + 1] += start[b];
        }
        let mut fill = start.clone();
        let mut heads = vec![0u32; pairs.len()];
        for (b, k) in pairs {
            heads[fill[b as usize] as usize] = k;
            fill[b as usize] += 1;
        }
        Some(BloomBlocks { side, nbx, start, heads, wide })
    }

    /// The heads that may cover column `(x, z)`.
    fn near(&self, x: i64, z: i64) -> impl Iterator<Item = u32> + '_ {
        let b = (z / self.side) as usize * self.nbx + (x / self.side) as usize;
        let range = match (self.start.get(b), self.start.get(b + 1)) {
            (Some(&a), Some(&e)) => a as usize..e as usize,
            _ => 0..0,
        };
        self.heads[range].iter().chain(&self.wide).copied()
    }
}

impl Blooms {
    pub(crate) fn near(
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        p: (f64, f64, f64),
        range: f64,
    ) -> Blooms {
        Blooms(
            bloom_candidates(view, fv, p, range)
                .unwrap_or_else(|| (0..fv.stands.len() as u32).collect())
                .into_iter()
                .filter_map(|i| {
                    let s = &fv.stands[i as usize];
                    (s.nectar > 0.0)
                        .then(|| bloom_layer(fv, s))
                        .flatten()
                        .map(|l| {
                            (
                                i64::from(s.site.x),
                                i64::from(s.site.z),
                                l.cell,
                                l.radius_v * l.radius_v,
                            )
                        })
                })
                .collect(),
            None,
        )
    }

    pub(crate) fn of(fv: &FloraView<'_>) -> Blooms {
        Blooms(fv.stands.iter().filter_map(|s| bloom_entry(fv, s)).collect(), None)
    }

    /// [`Blooms::of`], bucketed in blocks of `block_m` (FAUNA-MAPS M2): what a stage lends its
    /// flyers' fans.
    pub(crate) fn bucketed(view: &VoxelView<'_>, fv: &FloraView<'_>, block_m: f64) -> Blooms {
        let mut b = Blooms::of(fv);
        b.1 = BloomBlocks::of(view, &b.0, block_m);
        b
    }
}

/// Whether a fan ray's first hit at `cell` is a bloom: a cell of a nectar-holding stand's
/// flower head, or (for a terrain hit) a flowering vine face the ray entered.
#[allow(clippy::too_many_arguments)]
fn bloom_at_hit(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    blooms: &Blooms,
    cell: usize,
    terrain: bool,
    origin: (f64, f64, f64),
    dir: (f64, f64, f64),
    t: f64,
) -> bool {
    let c = view.config;
    let v = c.voxel_m;
    let (x, y, z) = c.coords(cell);
    let (x, y, z) = (i64::from(x), i64::from(y), z);
    if terrain {
        if fv.cover.face_count() == 0 {
            return false;
        }
        // The cell the ray came from, just before it entered.
        let back = (t - 1e-6).max(0.0);
        let (px, py, pz) = (
            ((origin.0 + dir.0 * back) / v).floor() as i64,
            ((origin.1 + dir.1 * back) / v).floor() as i64,
            ((origin.2 + dir.2 * back) / v).floor() as i64,
        );
        let w = i64::from(c.width);
        let mut ddx = (px - x).rem_euclid(w);
        if ddx > w / 2 {
            ddx -= w;
        }
        let face_dir = match (ddx, py - y, c.wrap().dz(i64::from(z), pz)) {
            (-1, 0, 0) => FaceDir::NegX,
            (1, 0, 0) => FaceDir::PosX,
            (0, 0, -1) => FaceDir::NegZ,
            (0, 0, 1) => FaceDir::PosZ,
            (0, -1, 0) => FaceDir::Down,
            _ => return false,
        };
        let face = VineFace::new(x as u32, y as u32, z, face_dir);
        return fv
            .cover
            .face(face)
            .is_some_and(|cf| cf.spur == SpurPhase::Flower && cf.nectar > 0.0);
    }
    let w = i64::from(c.width);
    let covers = |&(sx, sz, layer_cell, r2): &(i64, i64, i64, f64)| {
        if layer_cell != y {
            return false;
        }
        let mut dx = (x - sx).rem_euclid(w);
        if dx > w / 2 {
            dx -= w;
        }
        let dz = c.wrap().dz(sz, i64::from(z));
        ((dx * dx + dz * dz) as f64) <= r2
    };
    match &blooms.1 {
        None => blooms.0.iter().any(covers),
        Some(blocks) => {
            let hit = blocks.near(x, i64::from(z)).any(|k| covers(&blooms.0[k as usize]));
            // FAUNA-MAPS-2 oracle `bloom_hit`: the blocks' answer against every bloom's.
            if crate::maps::clock_oracle_on() {
                crate::maps::clock_book(crate::maps::ClockOracle::BloomHit, hit == blooms.0.iter().any(covers));
            }
            hit
        }
    }
}

/// The face of terrain cell `(x, y, z)` a ray entered it through: the cell it came from
/// just before `t`, one step away along an axis.
fn entered_face(
    view: &VoxelView<'_>,
    (x, y, z): (i64, i64, u32),
    origin: (f64, f64, f64),
    dir: (f64, f64, f64),
    t: f64,
) -> Option<VineFace> {
    let c = view.config;
    let v = c.voxel_m;
    let back = (t - 1e-6).max(0.0);
    let (px, py, pz) = (
        ((origin.0 + dir.0 * back) / v).floor() as i64,
        ((origin.1 + dir.1 * back) / v).floor() as i64,
        ((origin.2 + dir.2 * back) / v).floor() as i64,
    );
    let w = i64::from(c.width);
    let mut ddx = (px - x).rem_euclid(w);
    if ddx > w / 2 {
        ddx -= w;
    }
    let face_dir = match (ddx, py - y, c.wrap().dz(i64::from(z), pz)) {
        (-1, 0, 0) => FaceDir::NegX,
        (1, 0, 0) => FaceDir::PosX,
        (0, 0, -1) => FaceDir::NegZ,
        (0, 0, 1) => FaceDir::PosZ,
        (0, -1, 0) => FaceDir::Down,
        _ => return None,
    };
    Some(VineFace::new(x as u32, y as u32, z, face_dir))
}

/// Whether a cone ray's first hit at `cell` is **fruit** (F3, the seedporter's fruit cone):
/// a foliage cell of a stand hanging fruit, or (for a terrain hit) a latticevine face in
/// fruit, holding beads, that the ray entered.
pub(crate) fn fruit_at_hit(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    cell: usize,
    terrain: bool,
    origin: (f64, f64, f64),
    dir: (f64, f64, f64),
    t: f64,
) -> bool {
    let c = view.config;
    let (x, y, z) = c.coords(cell);
    let (x, y, z) = (i64::from(x), i64::from(y), z);
    if terrain {
        if fv.cover.face_count() == 0 {
            return false;
        }
        return entered_face(view, (x, y, z), origin, dir, t).is_some_and(|face| {
            fv.cover
                .face(face)
                .is_some_and(|cf| cf.spur == SpurPhase::Fruit && cf.fruit > 0.0)
        });
    }
    // Only a stand hangs fruit (a field owner has no `stand_in`): the field's layers are not read.
    stand_crown_layers_at(view, fv, x, z)
        .iter()
        .any(|(owner, l)| l.cell == y && owner.stand_in().and_then(|(site, place)| fv.stand_in(site, place)).is_some_and(|s| s.fruit > 0.0))
}

/// Walk the open segment to the nearest crown-box point. Coordinates are in the
/// picker's unwrapped ring image; VoxelView wraps x for the solidity query.
/// Each step crosses a voxel boundary, so work is O(reach / voxel_m).
fn fruit_segment_clear(view: &VoxelView<'_>, p: (f64, f64, f64), q: [f64; 3]) -> bool {
    let v = view.config.voxel_m;
    let p = [p.0 / v, p.1 / v, p.2 / v];
    let d = std::array::from_fn::<_, 3, _>(|i| q[i] / v - p[i]);
    let mut cell = p.map(|a| a.floor() as i64);
    let step = d.map(|a| {
        if a > 0.0 {
            1
        } else if a < 0.0 {
            -1
        } else {
            0
        }
    });
    let delta = d.map(|a| {
        if a == 0.0 {
            f64::INFINITY
        } else {
            1.0 / a.abs()
        }
    });
    let mut next = std::array::from_fn::<_, 3, _>(|i| {
        if step[i] == 0 {
            f64::INFINITY
        } else {
            let boundary = cell[i] + i64::from(step[i] > 0);
            (boundary as f64 - p[i]) / d[i]
        }
    });
    loop {
        if cell[1] < 0
            || cell[1] >= i64::from(view.config.height)
            || view.config.wrap().z(cell[2]).is_none_or(|z| view.is_solid(cell[0], cell[1] as u32, z))
        {
            return false;
        }
        let t = next.into_iter().fold(f64::INFINITY, f64::min);
        // The endpoint's crown voxel is checked separately. Do not enter the
        // voxel beyond an endpoint on a box face.
        if t >= 1.0 {
            return true;
        }
        for i in 0..3 {
            if next[i] == t {
                cell[i] += step[i];
                next[i] += delta[i];
            }
        }
    }
}

#[cfg(test)]
#[test]
fn fruit_segment_stops_at_intervening_rock_including_across_the_ring() {
    use cubarium_voxel::{Command, Config, Material, World};
    let mut world = World::empty(Config { width: 8, height: 8, depth: 8, voxel_m: 1.0, ..Config::default() });
    // Both endpoints are air. One path crosses x=3; the other crosses the seam at x=0.
    for (wall, p, q) in [
        (3, (2.5, 3.5, 3.5), [4.0, 3.5, 3.5]),
        (0, (7.5, 3.5, 3.5), [9.0, 3.5, 3.5]),
    ] {
        assert!(fruit_segment_clear(&world.view(), p, q));
        world.apply(Command::SetMaterial { x: wall, y: 3, z: 3, material: Material::Rock });
        assert!(!fruit_segment_clear(&world.view(), p, q));
        assert!(!fruit_segment_clear(&world.view(), (q[0], q[1], q[2]), [p.0, p.1, p.2]));
        world.apply(Command::SetMaterial { x: wall, y: 3, z: 3, material: Material::Air });
    }
}

/// **The nearest fruit within `reach` of `p`** (F3): a foliage cell of a stand hanging
/// fruit (any of its foliage layers holding foliage), or a latticevine face in fruit holding
/// beads and facing `p`. `(the source, its fruit stock)`; a stand wins a tie.
/// `stands` limits which stands count: `None` none, `Some(None)` any, `Some(Some(site))` the
/// one rooted on `site`.
pub(crate) fn fruit_in_reach(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    p: (f64, f64, f64),
    reach: f64,
    stands: Option<Option<Site>>,
) -> Option<(Bloom, f64)> {
    fruit_source_in_reach(view, fv, p, reach, stands).map(|(b, n, _)| (b, n))
}

/// [`fruit_in_reach`] with the place on its face of the stand it found (`FaceLayer::Plant`
/// for a vine): a face may hold a fruiting recruit beneath its top plant
/// (`FaceLayer::Under`), and the bite takes from the stand the mouth found. STILL-REST-4:
/// the bite took from the face's top plant, so a mouth at a fruiting recruit under a sward
/// held at fruit it could never take.
pub(crate) fn fruit_source_in_reach(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    p: (f64, f64, f64),
    reach: f64,
    stands: Option<Option<Site>>,
) -> Option<(Bloom, f64, FaceLayer)> {
    let broad = reach + 3.0 * view.config.voxel_m + 1.0;
    debug_assert!(crate::near::x_sorted(fv.stands));
    let [r0, r1] = crate::near::stands_in_x_band(view, fv.stands, p.0, broad);
    let got = match stands {
        None => fruit_among(view, fv, p, reach, stands, std::iter::empty()),
        Some(Some(site)) => fruit_among(view, fv, p, reach, stands, fv.stands_on(site).iter()),
        Some(None) => fruit_among(view, fv, p, reach, stands, fv.stands.range(r0).chain(fv.stands.range(r1))),
    };
    #[cfg(feature = "profile")]
    if cubarium_voxel::profile::oracle::on() {
        let scan = fruit_among(view, fv, p, reach, stands, fv.stands.iter());
        cubarium_voxel::profile::oracle::book(cubarium_voxel::profile::oracle::Check::FruitReach, scan == got);
    }
    got
}

#[cfg(test)]
pub(crate) fn fruit_in_reach_among<'a>(
    view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64,
    stands: Option<Option<Site>>, candidates: impl Iterator<Item = &'a cubarium_voxel_flora::Stand>,
) -> Option<(Bloom, f64)> {
    fruit_among(view, fv, p, reach, stands, candidates).map(|(b, n, _)| (b, n))
}

fn fruit_among<'a>(
    view: &VoxelView<'_>, fv: &FloraView<'_>, p: (f64, f64, f64), reach: f64,
    stands: Option<Option<Site>>, candidates: impl Iterator<Item = &'a cubarium_voxel_flora::Stand>,
) -> Option<(Bloom, f64, FaceLayer)> {
    let c = view.config;
    let v = c.voxel_m;
    let wrap_m = c.wrap_m();
    let mut best: Option<(f64, Bloom, f64, FaceLayer)> = None;
    for stand in candidates
        .filter(|s| s.fruit > 0.0 && stands.is_some_and(|only| only.is_none_or(|site| site == s.site)))
    {
        let sx = (f64::from(stand.site.x) + 0.5) * v;
        let sz = (f64::from(stand.site.z) + 0.5) * v;
        let (dx, dz) = wrap_m.delta((p.0, p.2), (sx, sz));
        if (dx * dx + dz * dz).sqrt() > reach + 3.0 * v + 1.0 {
            continue;
        }
        let (ox, oz) = (p.0 + dx - 0.5 * v, p.2 + dz - 0.5 * v);
        for layer in fv.profile_layers(stand) {
            if !layer.kind.bears_foliage() || !(layer.stock > 0.0) {
                continue;
            }
            let span = layer.radius_v.floor() as i64;
            let r2 = layer.radius_v * layer.radius_v;
            let y = (layer.cell as f64 * v, (layer.cell + 1) as f64 * v);
            for ddz in -span..=span {
                for ddx in -span..=span {
                    if ((ddx * ddx + ddz * ddz) as f64) > r2 {
                        continue;
                    }
                    let Some(gz) = c.wrap().z(i64::from(stand.site.z) + ddz) else {
                        continue;
                    };
                    let bx = ox + ddx as f64 * v;
                    let bz = oz + ddz as f64 * v;
                    let d = box_distance(p, (bx, bx + v), y, (bz, bz + v));
                    if d <= reach
                        && best.as_ref().is_none_or(|b| d < b.0)
                        && layer.cell >= 0
                        && layer.cell < i64::from(c.height)
                        && !view.is_solid(i64::from(stand.site.x) + ddx, layer.cell as u32, gz as u32)
                        && fruit_segment_clear(
                            view,
                            p,
                            [
                                p.0.clamp(bx, bx + v),
                                p.1.clamp(y.0, y.1),
                                p.2.clamp(bz, bz + v),
                            ],
                        )
                    {
                        best = Some((d, Bloom::Stand(stand.site), stand.fruit, stand.place));
                    }
                }
            }
        }
    }
    // VINE-C (Wrysk 2026-10-09, option C): a mouth at a vine takes in every face in reach,
    // so the stock it reads is their sum, named by the nearest.
    if let Some((face, d, total)) = vine_patch_stock(view, fv, p, reach, SpurPhase::Fruit) {
        if best.as_ref().is_none_or(|b| d < b.0) {
            best = Some((d, Bloom::Vine(face), total, FaceLayer::Plant));
        }
    }
    best.map(|(_, b, n, place)| (b, n, place))
}

/// A flyer's fan ray, first hit named, [`ConeHit::Bloom`] among them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fan_first_hit<O: crate::senses::CellOccupancy>(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    blooms: &Blooms,
    occupancy: &O,
    observer: u64,
    origin: (f64, f64, f64),
    dir: (f64, f64, f64),
    range: f64,
) -> Option<(f64, ConeHit)> {
    let (t, fine, cell) = crate::senses::ray_first_hit_cell(view, occupancy, observer, origin, dir, range)?;
    let hit = crate::cone_hit_of(fine);
    let bloom = match hit {
        ConeHit::FoliageCrown => bloom_at_hit(view, fv, blooms, cell, false, origin, dir, t),
        ConeHit::Terrain => bloom_at_hit(view, fv, blooms, cell, true, origin, dir, t),
        _ => false,
    };
    Some((t, if bloom { ConeHit::Bloom } else { hit }))
}

/// **Cover a flyer can hang under** (backlog §12, the rain roost): an underside it reaches
/// by rising straight up from `pose` — a solid over its disc, or a crown's foliage layer
/// over its centre's column — whose bottom its top meets no higher than its ceiling
/// (`band_max_m` over the support face below) lets it. The rule a rise ends on
/// ([`move_through_air`]).
pub(crate) fn cover_overhead(view: &VoxelView<'_>, fv: &FloraView<'_>, shape: Shape, band_max_m: f64, pose: &crate::Pose) -> bool {
    let c = view.config;
    let v = c.voxel_m;
    let Some(site) = support_below(view, pose.x, pose.z, pose.y_m) else {
        return false;
    };
    let ceiling = surface_m(site.y, v) + band_max_m;
    let top0 = pose.y_m + shape.h;
    let highest = ceiling + shape.h + EPS;
    if highest <= top0 {
        return false;
    }
    if roof_over(view, shape, pose.x, pose.z, top0, highest - top0).is_some_and(|(bottom, _)| bottom <= highest) {
        return true;
    }
    let Some(cz) = row_of(c, pose.z) else {
        return false;
    };
    crown_layers_at(view, fv, (pose.x / v).floor() as i64, cz).iter().any(|(_, l)| {
        let bottom = l.cell as f64 * v;
        bottom >= top0 - EPS && bottom <= highest
    })
}

/// **Sheltered** (the census's downpour reading, §3.8): something overhead within the
/// band — a solid or water cell in the centre's column, or a crown's foliage layer over
/// it.
pub fn flyer_sheltered(view: &VoxelView<'_>, fv: &FloraView<'_>, a: &Animal, band_max_m: f64) -> bool {
    let v = view.config.voxel_m;
    let base = a.pose.y_m;
    if clear_height(view, a.pose.x, a.pose.z, base, band_max_m) < band_max_m {
        return true;
    }
    let Some(cz) = row_of(view.config, a.pose.z) else {
        return false;
    };
    let head = base + 0.01;
    crown_layers_at(view, fv, (a.pose.x / v).floor() as i64, cz)
        .iter()
        .any(|(_, l)| l.cell as f64 * v >= head - EPS && l.cell as f64 * v <= base + band_max_m)
}

/// **The open air** a flyer can reach (bellwing3 item 2): cells that are not solid, not
/// under standing water, and no higher than `band_max_m` over the support face below them,
/// split into 6-connected components (a point body), with the largest named the open air.
/// `founder_tally reach`'s rule.
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct OpenAir {
    width: usize,
    height: usize,
    cells: usize,
    open: Vec<u64>,
}

impl std::fmt::Debug for OpenAir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OpenAir {{ cells: {} }}", self.cells)
    }
}

impl OpenAir {
    pub(crate) fn build(view: &VoxelView<'_>, band_max_m: f64) -> OpenAir {
        let c = view.config;
        let v = c.voxel_m;
        let (w, d, h) = (c.width as usize, c.depth as usize, c.height as usize);
        let wrap_z = c.topology.wraps_z();
        let idx = |x: usize, y: usize, z: usize| (z * h + y) * w + x;
        let cells = w * h * d;
        // Evaluate each supported void run once. The old voxel predicate searched down
        // for its support and summed the same standing water for every voxel and rejected
        // flood neighbour: a height-squared scan when columns had no solid masks.
        let mut open = vec![0u64; cells.div_ceil(64)];
        for z in 0..d {
            for x in 0..w {
                for s in view.supports_in_column(x as i64, z as u32) {
                    let top = surface_m(s, v);
                    let water = view.standing_depth_m(x as i64, s, z as u32);
                    for y in s as usize + 1..h {
                        let base = y as f64 * v;
                        if !(base <= top + band_max_m + EPS)
                            || view.is_solid(x as i64, y as u32, z as u32)
                        {
                            break;
                        }
                        if base + EPS >= top + water {
                            let k = idx(x, y, z);
                            open[k / 64] |= 1 << (k % 64);
                        }
                    }
                }
            }
        }
        let mut visited = vec![0u64; open.len()];
        let mut stack = Vec::new();
        // Keep only membership, not component labels. A second flood from the winning
        // seed avoids retaining a world-sized list of that component's cells.
        let mut flood = |seed: usize, bits: &mut [u64], allowed: &[u64]| {
            bits[seed / 64] |= 1 << (seed % 64);
            stack.push(seed);
            let mut n = 0usize;
            while let Some(k) = stack.pop() {
                n += 1;
                let (x, y, z) = (k % w, k / w % h, k / w / h);
                let mut visit = |a: usize, b: usize, cc: usize| {
                    let k = idx(a, b, cc);
                    let mask = 1 << (k % 64);
                    if bits[k / 64] & mask == 0
                        && allowed[k / 64] & mask != 0
                    {
                        bits[k / 64] |= mask;
                        stack.push(k);
                    }
                };
                visit((x + 1) % w, y, z);
                visit((x + w - 1) % w, y, z);
                if y + 1 < h {
                    visit(x, y + 1, z);
                }
                if y > 0 {
                    visit(x, y - 1, z);
                }
                // z's neighbours: across a torus's seam, none past a ring's walls.
                if z + 1 < d {
                    visit(x, y, z + 1);
                } else if wrap_z {
                    visit(x, y, 0);
                }
                if z > 0 {
                    visit(x, y, z - 1);
                } else if wrap_z {
                    visit(x, y, d - 1);
                }
            }
            n
        };
        let mut largest = 0;
        let mut seed = None;
        // Bit order is the old z/y/x seed order, including last-component-wins ties.
        for word in 0..open.len() {
            loop {
                let remaining = open[word] & !visited[word];
                if remaining == 0 {
                    break;
                }
                let k = word * 64 + remaining.trailing_zeros() as usize;
                let n = flood(k, &mut visited, &open);
                if n >= largest {
                    largest = n;
                    seed = Some(k);
                }
            }
        }
        // Reuse the candidate buffer: two bitsets, as before.
        open.fill(0);
        if let Some(seed) = seed {
            flood(seed, &mut open, &visited);
        }
        OpenAir {
            width: w,
            height: h,
            cells,
            open,
        }
    }

    /// Whether the air cell over support face `site` is in the open air.
    pub(crate) fn over_face_is_open(&self, site: Site) -> bool {
        self.cell_is_open(site.x, site.y + 1, site.z)
    }

    /// Whether the air cell `(x, y, z)` is part of the open air.
    pub(crate) fn cell_is_open(&self, x: u32, y: u32, z: u32) -> bool {
        let y = y as usize;
        if y >= self.height {
            return false;
        }
        let Some(k) = (z as usize).checked_mul(self.height).and_then(|n| n.checked_add(y))
            .and_then(|n| n.checked_mul(self.width)).and_then(|n| n.checked_add(x as usize)) else { return false };
        k < self.cells && self.open.get(k / 64).is_some_and(|word| word & (1 << (k % 64)) != 0)
    }
}

crate::memory::owner!(OpenAir { vectors [open] maps [] fields [] });

#[cfg(test)]
mod open_air_bits_tests {
    use super::*;
    struct DenseOpenAir {
        width: usize,
        height: usize,
        comp: Vec<u32>,
        open: u32,
    }

    impl std::fmt::Debug for DenseOpenAir {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(
                f,
                "DenseOpenAir {{ cells: {}, open: {} }}",
                self.comp.len(),
                self.open
            )
        }
    }

    impl DenseOpenAir {
        fn build(view: &VoxelView<'_>, band_max_m: f64) -> DenseOpenAir {
            let c = view.config;
            let v = c.voxel_m;
            let (w, d, h) = (c.width as usize, c.depth as usize, c.height as usize);
            let wrap_z = c.topology.wraps_z();
            let idx = |x: usize, y: usize, z: usize| (z * h + y) * w + x;
            let air = |x: usize, y: usize, z: usize| -> bool {
                if y == 0 || view.is_solid(x as i64, y as u32, z as u32) {
                    return false;
                }
                let Some(s) = view.highest_support_in(x as i64, z as u32, 0, (y - 1) as u32) else {
                    return false;
                };
                let top = surface_m(s, v);
                let water = view.standing_depth_m(x as i64, s, z as u32);
                let base = y as f64 * v;
                base <= top + band_max_m + EPS && base + EPS >= top + water
            };
            let mut comp = vec![u32::MAX; w * h * d];
            let mut sizes: Vec<u64> = Vec::new();
            let mut stack = Vec::new();
            for z in 0..d {
                for y in 0..h {
                    for x in 0..w {
                        if comp[idx(x, y, z)] != u32::MAX || !air(x, y, z) {
                            continue;
                        }
                        let id = sizes.len() as u32;
                        comp[idx(x, y, z)] = id;
                        stack.push((x, y, z));
                        let mut n = 0u64;
                        while let Some((x, y, z)) = stack.pop() {
                            n += 1;
                            let mut visit = |a: usize, b: usize, cc: usize, stack: &mut Vec<(usize, usize, usize)>| {
                            if comp[idx(a, b, cc)] == u32::MAX && air(a, b, cc) {
                                comp[idx(a, b, cc)] = id;
                                stack.push((a, b, cc));
                            }
                        };
                            visit((x + 1) % w, y, z, &mut stack);
                            visit((x + w - 1) % w, y, z, &mut stack);
                            if y + 1 < h {
                                visit(x, y + 1, z, &mut stack);
                            }
                            if y > 0 {
                                visit(x, y - 1, z, &mut stack);
                            }
                            if z + 1 < d {
                                visit(x, y, z + 1, &mut stack);
                            } else if wrap_z {
                                visit(x, y, 0, &mut stack);
                            }
                            if z > 0 {
                                visit(x, y, z - 1, &mut stack);
                            } else if wrap_z {
                                visit(x, y, d - 1, &mut stack);
                            }
                        }
                        sizes.push(n);
                    }
                }
            }
            let open = (0..sizes.len())
                .max_by_key(|&k| sizes[k])
                .map_or(u32::MAX, |k| k as u32);
            DenseOpenAir {
                width: w,
                height: h,
                comp,
                open,
            }
        }

        /// Whether the air cell over support face `site` is in the open air.
        fn over_face_is_open(&self, site: Site) -> bool {
            self.cell_is_open(site.x, site.y + 1, site.z)
        }

        /// Whether the air cell `(x, y, z)` is part of the open air.
        fn cell_is_open(&self, x: u32, y: u32, z: u32) -> bool {
            let y = y as usize;
            if y >= self.height || self.open == u32::MAX {
                return false;
            }
            let k = (z as usize * self.height + y) * self.width + x as usize;
            self.comp.get(k).is_some_and(|&c| c == self.open)
        }
    }

    fn parity(world: &cubarium_voxel::World) {
        let view = world.view();
        for band in [0.0, 0.25, 0.75, 4.0] {
            let dense = DenseOpenAir::build(&view, band);
            let bits = OpenAir::build(&view, band);
            for z in 0..=view.config.depth {
                for y in 0..=view.config.height {
                    for x in 0..view.config.width {
                        assert_eq!(
                            bits.cell_is_open(x, y, z),
                            dense.cell_is_open(x, y, z),
                            "cell ({x},{y},{z}), band {band}"
                        );
                        let site = Site { x, y, z };
                        assert_eq!(bits.over_face_is_open(site), dense.over_face_is_open(site));
                    }
                }
            }
            assert_eq!(bits.open.len(), bits.cells.div_ceil(64));
        }
    }

    #[test]
    fn supported_runs_match_dense_air_across_tall_word_boundaries() {
        use cubarium_voxel::{Command, Config, Material, World};
        for height in [130, 256, 259] {
            let mut world = World::empty(Config {
                width: 3, height, depth: 3, voxel_m: 0.25, ..Config::default()
            });
            for z in 0..3 {
                for x in 0..3 {
                    for y in [0, 125, 127, 128, 254, 255, 257] {
                        if y < height && (x + z + y) % 3 != 0 {
                            world.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
                        }
                    }
                }
            }
            for y in [126, 128, 129, 255, 256] {
                if y < height {
                    world.apply(Command::AddWater { x: 0, y, z: 1, volume_m3: 0.25f64.powi(3) });
                }
            }
            parity(&world);
        }
    }

    #[test]
    fn open_air_bits_match_dense_caves_overhangs_seam_edges_and_digs() {
        use cubarium_voxel::{Command, Config, Material, World};
        let mut world = World::empty(Config {
            width: 9,
            height: 8,
            depth: 5,
            voxel_m: 0.25,
            ..Config::default()
        });
        parity(&world); // no supported air
        for z in 0..5 {
            for y in 1..8 {
                for x in 0..9 {
                    // Floor, roof, and walls: isolated rooms, an overhang, a room
                    // connected only through the x seam, and bounded z edges.
                    if y == 1 || y == 5 || x == 2 || x == 6 || z == 2 {
                        world.apply(Command::SetMaterial {
                            x,
                            y,
                            z,
                            material: Material::Rock,
                        });
                    }
                }
            }
        }
        parity(&world); // equal-sized enclosed rooms also exercise ties
        world.apply(Command::AddWater {
            x: 0,
            y: 2,
            z: 0,
            volume_m3: 0.25f64.powi(3),
        });
        parity(&world);
        for (x, y, z) in [(2, 3, 0), (6, 3, 4), (0, 5, 0), (8, 5, 4), (4, 3, 2)] {
            world.apply(Command::SetMaterial {
                x,
                y,
                z,
                material: Material::Air,
            });
            parity(&world);
        }
    }
}

#[cfg(test)]
#[path = "wrap_flight_tests.rs"]
mod wrap_flight_tests;
#[cfg(test)]
#[path = "fm2_bloom_tests.rs"]
mod fm2_tests;

/// FAUNA-MAPS M2: the blooms by block hold, for every column, every head whose disc covers it,
/// so the hit test's answer is the scan's.
#[cfg(test)]
mod bloom_block_tests {
    use super::*;
    use cubarium_voxel::{Config as VoxelConfig, Topology, World};

    #[test]
    fn every_covering_head_is_a_candidate_of_its_block() {
        for (topology, w, d) in [(Topology::Torus, 37, 23), (Topology::Ring, 40, 16), (Topology::Torus, 8, 8)] {
            let world = World::empty(VoxelConfig { width: w, height: 8, depth: d, voxel_m: 0.125, topology, ..VoxelConfig::default() });
            let view = world.view();
            let wrap = view.config.wrap();
            let mut seed = 0x2545_f491_u64;
            let mut next = || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                seed >> 33
            };
            let mut list: Vec<(i64, i64, i64, f64)> = Vec::new();
            for k in 0..60 {
                let r2 = match k % 10 {
                    0 => 0.0,
                    1 => f64::INFINITY,
                    2 => f64::NAN,
                    3 => -1.0,
                    4 => (f64::from(w) * 0.6).powi(2),
                    5 => 24.999_999,
                    _ => (next() % 40) as f64 + (next() % 1000) as f64 / 1000.0,
                };
                // Heads at the seams too.
                let sx = if k % 7 == 0 { i64::from(w) - 1 } else { (next() % u64::from(w)) as i64 };
                let sz = if k % 5 == 0 { 0 } else { (next() % u64::from(d)) as i64 };
                list.push((sx, sz, 0, r2));
            }
            for block_m in [0.125, 0.5, 1.0, 3.0, 100.0] {
                let blocks = BloomBlocks::of(&view, &list, block_m).expect("a world");
                for z in 0..i64::from(d) {
                    for x in 0..i64::from(w) {
                        let near: Vec<u32> = blocks.near(x, z).collect();
                        for (k, &(sx, sz, _, r2)) in list.iter().enumerate() {
                            let dx = wrap.dx(sx, x);
                            let dz = wrap.dz(sz, z);
                            if ((dx * dx + dz * dz) as f64) <= r2 {
                                assert!(near.contains(&(k as u32)), "{topology:?} {w}x{d} block {block_m}: head {k} {:?} covers ({x}, {z})", list[k]);
                            }
                        }
                    }
                }
            }
        }
    }
}

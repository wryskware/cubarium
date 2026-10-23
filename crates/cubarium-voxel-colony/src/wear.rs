//! **Wall wear and shelter comfort** (WALL-MATERIALS; Wrysk's Q3, 2026-10-22: "stone is the
//! most durable but takes much longer. wood is maybe the most comfortable, but also costs a lot
//! of the world's ecology").
//!
//! **Wear** ([`pass`], at the Commit every `dig.wear_period_s`): water wears a built wall cell.
//! Each pass reads, at every built wall cell of every building, the water it found there
//! ([`wetness`]): **soak**, its pore water above field capacity as a share of what lies between
//! field capacity and full (rain soaking into it), and **flow**, the deepest free water against
//! one of its six faces (a void fraction: a pond or a stream at its foot). The cell's wear rises
//! by `(soak / soak_life_s + flow / flow_life_s) × period` ([`rate`], its material's knobs; a
//! life of 0 never wears). At 1 the cell wears out, in one batch of the terrain change record:
//! - a wall paid in cells (packed earth in spoil, dressed stone in dug rock) turns back into
//!   its stock's material **in place** (soil, rock): one embodied cell to the world (booked
//!   `cells_to_world`), any more it embodied (a rammed cell takes 1–2 cells of spoil) set down
//!   loose on it, its parcels handed back to the plants; the cell stays the building's, marked
//!   worn, and its rebuild rams that soil again (`jobs::build`);
//! - a timber wall rots away: the cell turns to air and its wood goes to the dead-wood pool of
//!   the face below (the plants' `return_from_colony`, booked `to_flora`; loose on the spot if
//!   no face there takes it).
//!
//! Either way the cell is unbuilt (booked `cells_unbuilt`), the building is no longer complete
//! (so no one sleeps in it as a shelter) and its Build designations open again: **a repair is a
//! rebuild of the cell**. Wear shows only as the cell changing material at the end.
//!
//! **Comfort** ([`cover`]): a colonist lying inside a complete shelter has its sleep upkeep cut
//! by its wall material's `sleep_saving` (the body's `sleep_cover`, set by the boundary): a
//! shelter keeps a sleeper's heat in, timber best. Read only while the body sleeps.

use cubarium_voxel::{CellEdit, Material, VoxelView};
use cubarium_voxel_fauna::settlement::{WallKnobs, WallMaterial};
use cubarium_voxel_fauna::{Animal, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::{DugParcel, Site};

use crate::buildings::{Building, BuildingKind};
use crate::commit::CommitCx;
use crate::designate::{Designation, DesignationKind, Status};
use crate::stock::{Cell, Held, Stock};

/// The wear pass's period in ticks (at least one).
pub fn period_ticks(knobs: &SettlementConfig) -> u64 {
    SettlementConfig::ticks(knobs.dig.wear_period_s, TICK_HZ).max(1)
}

/// **The water at cell `c`** in `view`, `(soak, flow)`, each in `[0, 1]` (module note).
pub fn wetness(view: &VoxelView<'_>, c: Cell) -> (f64, f64) {
    let wc = view.config;
    let (x, y, z) = (i64::from(c[0]), c[1], c[2]);
    let m = view.material_at(x, y, z);
    let fc = wc.materials.field_capacity(m);
    let soak = if wc.materials.pore_capacity(m) > 0.0 && fc < 1.0 { ((view.pore_at(x, y, z) - fc) / (1.0 - fc)).clamp(0.0, 1.0) } else { 0.0 };
    let mut flow: f64 = 0.0;
    for (dx, dy, dz) in [(1i64, 0i64, 0i64), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
        let ny = i64::from(y) + dy;
        let Some(nz) = wc.wrap().z(i64::from(z) + dz) else { continue };
        if ny < 0 || ny >= i64::from(wc.height) {
            continue;
        }
        let ny = ny as u32;
        if !view.material_at(x + dx, ny, nz).is_solid() {
            flow = flow.max(view.free_at(x + dx, ny, nz).clamp(0.0, 1.0));
        }
    }
    (soak, flow)
}

/// **A wall cell's wear per second** at wetness `(soak, flow)`: `soak / soak_life_s + flow /
/// flow_life_s`, a life of 0 adding nothing.
pub fn rate(k: &WallKnobs, (soak, flow): (f64, f64)) -> f64 {
    let term = |w: f64, life: f64| if life > 0.0 { w / life } else { 0.0 };
    term(soak, k.soak_life_s) + term(flow, k.flow_life_s)
}

/// What a worn-out wall cell of `w` turns into: its stock's own material in place for a cells
/// stock (soil for packed earth, rock for dressed stone), air for timber.
pub fn worn_to(w: WallMaterial) -> Material {
    match w {
        WallMaterial::Timber => Material::Air,
        WallMaterial::Stone => Material::Rock,
        WallMaterial::Earth => Material::Soil,
    }
}

/// **The wear pass** (module note), at the Commit, between the flush and the clock.
pub(crate) fn pass(cx: &mut CommitCx<'_>) {
    let knobs = *cx.knobs();
    let dt = knobs.dig.wear_period_s.max(0.0);
    if dt <= 0.0 {
        return;
    }
    // Wear every built wall cell still standing as built; collect the worn-out ones.
    let mut worn: Vec<(usize, Cell, WallMaterial)> = Vec::new();
    {
        let view = cx.world.view();
        for (bi, b) in cx.state.buildings.0.iter_mut().enumerate() {
            for c in b.cells.iter_mut().filter(|c| c.built) {
                let Some(w) = WallMaterial::of(c.material) else { continue };
                if view.material_at(i64::from(c.cell[0]), c.cell[1], c.cell[2]) != c.material {
                    continue;
                }
                let r = rate(knobs.dig.walls.of(w), wetness(&view, c.cell));
                if r > 0.0 {
                    c.wear += r * dt;
                    if c.wear >= 1.0 {
                        worn.push((bi, c.cell, w));
                    }
                }
            }
        }
    }
    if worn.is_empty() {
        return;
    }
    // One batch of the terrain change record, and what the world shows changed.
    let edits: Vec<CellEdit> = worn.iter().map(|&(_, c, w)| CellEdit { x: i64::from(c[0]), y: c[1], z: c[2], material: worn_to(w) }).collect();
    let before: Vec<Material> = worn.iter().map(|&(_, c, _)| cx.world.view().material_at(i64::from(c[0]), c[1], c[2])).collect();
    cx.world.apply_batch(&edits);
    let wc = cx.world.config().clone();
    let v = wc.voxel_m;
    let site = |c: Cell| Site { x: c[0], y: c[1], z: c[2] };
    let mut exposed: Vec<Site> = Vec::new();
    for (&(_, c, _), was) in worn.iter().zip(&before) {
        let now = cx.world.view().material_at(i64::from(c[0]), c[1], c[2]);
        if now != *was {
            cx.state.ledger.world_delta[*was as usize] -= 1;
            cx.state.ledger.world_delta[now as usize] += 1;
        }
        let air_above = c[1] + 1 >= wc.height || !cx.world.view().material_at(i64::from(c[0]), c[1] + 1, c[2]).is_solid();
        if now.is_solid() && air_above {
            exposed.push(site(c));
        }
        if !now.is_solid() && c[1] > 0 && cx.world.view().material_at(i64::from(c[0]), c[1] - 1, c[2]).is_solid() {
            exposed.push(site([c[0], c[1] - 1, c[2]]));
        }
    }
    exposed.sort();
    exposed.dedup();
    cx.flora.expose(&exposed);
    // Each worn cell's embodied stock back to the world, the cell unbuilt, the building reopened.
    for (bi, c, w) in worn {
        let top = [(f64::from(c[0]) + 0.5) * v, (f64::from(c[1]) + 1.0) * v, (f64::from(c[2]) + 0.5) * v];
        let b = &mut cx.state.buildings.0[bi];
        b.complete = false;
        let sc = b.cell_mut(c).expect("worn from it");
        sc.built = false;
        sc.wear = 0.0;
        sc.worn = worn_to(w).is_solid();
        let embodied = sc.stock.take();
        cx.state.ledger.cells_unbuilt[w.material() as usize] += 1;
        if let Some(held) = embodied {
            settle_embodied(cx, held, c, top);
        }
        reopen(cx, bi);
    }
}

/// A worn cell's embodied stock back to the world (module note).
fn settle_embodied(cx: &mut CommitCx<'_>, held: Held, c: Cell, top: [f64; 3]) {
    let Held { id, stock } = held;
    match stock {
        // One cell of it is the cell's new material in place; its parcels to the plants on the
        // face; the rest of it loose on the cell.
        Stock::Cells { material, count, parcels } => {
            if count >= 1 {
                cx.state.ledger.cells_to_world[material as usize] += 1;
            }
            let mut left: Vec<DugParcel> = Vec::new();
            for p in parcels {
                if let Err(p) = give_plants(cx, Site { x: c[0], y: c[1], z: c[2] }, p) {
                    left.push(p);
                }
            }
            let rest = Stock::Cells { material, count: count.saturating_sub(1), parcels: left };
            if !rest.is_empty() {
                cx.state.put_loose(Held { id, stock: rest }, top);
            }
        }
        // Rotted wood to the dead-wood pool of the face below; loose on the spot if none takes it.
        Stock::Bio { food, amount } => {
            let below = Site { x: c[0], y: c[1].saturating_sub(1), z: c[2] };
            let wood = DugParcel { dead_wood: amount, ..DugParcel::default() };
            if give_plants(cx, below, wood).is_err() {
                cx.state.put_loose(Held { id, stock: Stock::Bio { food, amount } }, top);
            }
        }
        other => cx.state.put_loose(Held { id, stock: other }, top),
    }
}

/// `parcel` to the plants at `site` (`return_from_colony`, booked `to_flora`), or back.
fn give_plants(cx: &mut CommitCx<'_>, site: Site, parcel: DugParcel) -> Result<(), DugParcel> {
    if parcel == DugParcel::default() {
        return Ok(());
    }
    let total = parcel.total(cx.flora.config());
    cx.flora.return_from_colony(site, parcel)?;
    cx.state.ledger.to_flora(total);
    Ok(())
}

/// **Building `bi`'s Build designations open again** (a repair is a rebuild): its done ones
/// reopened, or `dig.crews` new ones when it has none.
fn reopen(cx: &mut CommitCx<'_>, bi: usize) {
    let id = cx.state.buildings.0[bi].id;
    let tick = cx.tick;
    let mine = |d: &Designation| matches!(d.kind, DesignationKind::Build { blueprint } if blueprint == id);
    let mut any = false;
    for d in cx.state.designations.list.iter_mut().filter(|d| mine(d)) {
        any = true;
        if d.status == Status::Done {
            d.status = Status::Open;
            d.since = tick;
            d.blocked = None;
            d.reasons = [0; crate::Blocked::ALL.len()];
        }
    }
    if !any {
        let normal = cx.knobs().orders.normal_dots();
        for _ in 0..cx.knobs().dig.crews.max(1) {
            let d = cx.state.ids.take();
            cx.state.designations.push(Designation::new(
                d,
                DesignationKind::Build { blueprint: id },
                tick,
                normal,
                crate::Delivery::Instant,
            ));
        }
    }
}

/// **Whether a body standing at `(x, y, z)` (metres) is inside shelter `b`**: its column strictly
/// within the walls' ring (x wrapped round the world, z too on a torus) and its feet between the
/// floor and the roof.
pub fn inside(b: &Building, wrap: cubarium_voxel::Wrap, voxel_m: f64, at: [f64; 3]) -> bool {
    if b.cells.is_empty() {
        return false;
    }
    // x (and z on a torus) as signed offsets from the building's origin column, round the world.
    let (w, ox) = (i64::from(wrap.width), i64::from(b.origin[0]));
    let off = |x: i64| (x - ox + w / 2).rem_euclid(w) - w / 2;
    let (d, oz) = (i64::from(wrap.depth), i64::from(b.origin[2]));
    let off_z = |z: i64| if wrap.wrap_z { (z - oz + d / 2).rem_euclid(d) - d / 2 } else { z };
    let xs = b.cells.iter().map(|c| off(i64::from(c.cell[0])));
    let (x0, x1) = (xs.clone().min().unwrap_or(0), xs.max().unwrap_or(0));
    let zs = b.cells.iter().map(|c| off_z(i64::from(c.cell[2])));
    let (z0, z1) = (zs.clone().min().unwrap_or(0), zs.max().unwrap_or(0));
    let (y0, y1) = (b.cells.iter().map(|c| c.cell[1]).min().unwrap_or(0), b.cells.iter().map(|c| c.cell[1]).max().unwrap_or(0));
    let (cx, cy, cz) = ((at[0] / voxel_m).floor() as i64, (at[1] / voxel_m).floor() as i64, (at[2] / voxel_m).floor() as i64);
    let (rx, rz) = (off(cx), off_z(cz));
    rx > x0 && rx < x1 && rz > z0 && rz < z1 && cy >= i64::from(y0) - 1 && cy < i64::from(y1)
}

/// **The sleep cover of `body`** (module note): the largest `sleep_saving` of the complete
/// shelters it is inside, 0 in the open.
pub(crate) fn cover(f: &crate::boundary::Frozen<'_>, body: &Animal) -> f64 {
    let at = [body.pose.x, body.pose.y_m, body.pose.z];
    f.state
        .buildings
        .0
        .iter()
        .filter(|b| b.kind == BuildingKind::Shelter && b.complete)
        .filter(|b| inside(b, f.world.config.wrap(), f.voxel_m, at))
        .filter_map(|b| b.wall())
        .map(|w| f.knobs.dig.walls.of(w).sleep_saving.clamp(0.0, 1.0))
        .fold(0.0, f64::max)
}

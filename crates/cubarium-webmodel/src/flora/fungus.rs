//! **The glowcap at zone scale** (MYC-WEBMODEL, `design/glowcap-troops-plan-2026-12-14.md`):
//! the game's hidden mycelium and its troops (`cubarium-voxel-flora`, `mycelium.rs`), as one
//! pool per zone.
//!
//! Each zone holds a **mycelium pool** (organic, mineral, energy), a **fruiting store** and a
//! **caps pool**, stepped under the game's rules 1 to 4 and 6 with the game's own knobs
//! ([`MyceliumConfig`], `FloraConfig::mycelium`, read through the shared config):
//!
//! 1. **Capacity** `K = k_litter · litter + k_wood · dead_wood + dark_capacity_per_m2 · area ·
//!    darkness` of the zone's own pools and area.
//! 2. **Food**: upkeep, then logistic growth `growth · w · m · (1 − m/K)`, then fruiting
//!    `fruit · w · m` while the store is under its cap, paid by the seep and then from the
//!    zone's litter and dead wood pro rata (`food_yield` of it tissue, the rest respired), up
//!    to `uptake · w · m · dt` and never more than half the pools. Unpaid upkeep is respired
//!    out of the mycelium.
//! 3. **The seep**: in the dark, `seep · darkness · w · m · dt` of drip water pays wants too.
//! 4. **Drying and sun**: under `dry_below`, `(dry_death + sun_death · sun) · (1 − w/dry_below)
//!    · m` to the litter; over `K`, `over_death` of the excess. A losing pool that would fall
//!    under the floor of one face per network dies whole.
//! 6. **The flush**: the wet spell grows while `w ≥ flush_wet` and breaks under `dry_below`;
//!    with no troop standing, a full store and `wet_s ≥ flush_wet_s`, the pool puts its troops
//!    up; they take the store over `troop_rise_s`, stand `troop_life_s`, fade over
//!    `troop_fade_s`, and wither on drying ground `cap_dry_factor` times as fast as the
//!    mycelium.
//!
//! **Aggregation.** No spread, no spores, no networks of its own and no troop positions: a
//! zone's flush is its pool's. The pool stands for the [`Fungus::nets`] networks the game's
//! census counted in the zone, all of one size and all flushing together, so the store cap and
//! the troops are `nets` networks' worth (`nets · store_cap(mass / nets)`). The logistic
//! approach to the zone's whole capacity stands in for the spread that fills it in the game.
//! The wetness is the zone's mean on the faces holding mycelium ([`super::zones::Reading`]),
//! the sun the zone's sky under its mean crown cover. The webmodel's litter keeps no mineral
//! of its own (a death's mineral goes to the site pools), so tissue's mineral is drawn from
//! the zone's site pools and a death's or a respiration's goes back to them, as the game's
//! face pool and litter together do. The half keeps no energy ledger: the pools carry their
//! energy at `energy_density`, and what is respired is not booked as heat.

use cubarium_voxel_flora::{MyceliumConfig, Taken};

/// One zone's fungus: its pools, its wet spell and its troops.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fungus {
    /// The mycelium, kg dry, with its mineral and energy.
    pub myc: Taken,
    /// The fruiting store, filled by fruiting and spent on the troops.
    pub store: Taken,
    /// The caps standing.
    pub caps: Taken,
    /// How many networks the pool stands for (the game's census, fixed): the store cap and
    /// the troops are this many networks' worth. Read as at least 1 while mycelium lives.
    pub nets: f64,
    /// Seconds the zone has been wet without a break.
    pub wet_s: f64,
    /// The troops standing (one per network, all of an age).
    pub troop: Option<Troop>,
    /// Flushes so far.
    pub flushes: u32,
}

/// The zone's troops: the store they took at the flush and their age.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Troop {
    /// The most caps they hold (the store at the flush), kg, all the zone's troops together.
    pub peak: f64,
    /// Seconds since the flush.
    pub age_s: f64,
}

impl Fungus {
    /// The networks the pool stands for while mycelium lives: at least one.
    pub fn networks(&self) -> f64 {
        if self.myc.organic > 0.0 { self.nets.max(1.0) } else { 0.0 }
    }

    /// The store cap and flush size: `nets` networks of `mass / nets` each
    /// ([`MyceliumConfig::store_cap`]).
    pub fn store_cap(&self, c: &MyceliumConfig) -> f64 {
        let n = self.networks();
        if n > 0.0 { n * c.store_cap(self.myc.organic / n) } else { 0.0 }
    }

    /// Troops standing (one per network while any caps stand or they are still rising).
    pub fn troops(&self) -> f64 {
        if self.troop.is_some() { self.networks().max(1.0) } else { 0.0 }
    }

    /// Organic held: mycelium, store and caps.
    pub fn organic(&self) -> f64 {
        self.myc.organic + self.store.organic + self.caps.organic
    }

    /// Mineral held: mycelium, store and caps.
    pub fn mineral(&self) -> f64 {
        self.myc.mineral + self.store.mineral + self.caps.mineral
    }

    /// What a mouth can take: every cap, and `graze_fraction` of the mycelium.
    pub fn takeable(&self, c: &MyceliumConfig) -> f64 {
        self.caps.organic.max(0.0) + c.graze_fraction.clamp(0.0, 1.0) * self.myc.organic.max(0.0)
    }

    /// **A bite**: up to `want` of [`Fungus::takeable`], the caps first and then the mycelium.
    /// Returns `(caps, mycelium)` taken, each with its mineral and energy.
    pub fn take(&mut self, c: &MyceliumConfig, want: f64) -> (Taken, Taken) {
        if !(want > 0.0) {
            return (Taken::default(), Taken::default());
        }
        let from_caps = want.min(self.caps.organic.max(0.0));
        let caps = take_amount(&mut self.caps, from_caps);
        let edible = c.graze_fraction.clamp(0.0, 1.0) * self.myc.organic.max(0.0);
        let myc = take_amount(&mut self.myc, (want - caps.organic).min(edible).max(0.0));
        (caps, myc)
    }
}

/// What a zone's pool reads this step.
#[derive(Clone, Copy, Debug, Default)]
pub struct Read {
    /// Wetness `w`, 0..1: the glowcap's moisture ramp, never under `dark_damp · darkness`.
    pub wet: f64,
    /// The glowcap's darkness ramp of the terrain sky.
    pub dark: f64,
    /// Sky × canopy transmission × daylight.
    pub sun: f64,
    /// The zone's litter and dead wood, kg.
    pub litter: f64,
    pub dead_wood: f64,
    /// The zone's area and one face's, m².
    pub area_m2: f64,
    pub face_m2: f64,
    /// The zone's site mineral, all occupants' pools together (what tissue can draw on).
    pub mineral: f64,
    pub dt: f64,
}

/// What one step moved; the caller books it on the zone.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flows {
    /// Food taken from the litter and the dead wood, and drip water's.
    pub take_litter: f64,
    pub take_wood: f64,
    pub seep: f64,
    /// Organic respired: the food not built, and the upkeep starved out of the mycelium.
    pub respired: f64,
    /// Of `respired`, the mycelium's own (starved upkeep).
    pub myc_respired: f64,
    /// Mycelium grown, and fruiting paid into the store.
    pub grown: f64,
    pub fruited: f64,
    /// Organic to the litter: the mycelium's deaths, the caps', the store's spill.
    pub to_litter: f64,
    pub myc_to_litter: f64,
    pub caps_to_litter: f64,
    pub store_to_litter: f64,
    /// Caps built from the store.
    pub caps_built: f64,
    /// Mineral to the zone's site pools (the seep's, a respiration's, a death's), and drawn
    /// from them (tissue built).
    pub mineral_to_pools: f64,
    pub mineral_from_pools: f64,
}

/// Take `amount` organic of a triple, pro rata.
fn take_amount(t: &mut Taken, amount: f64) -> Taken {
    if !(amount > 0.0) || !(t.organic > 0.0) {
        return Taken::default();
    }
    take_share(t, amount / t.organic)
}

/// Take `share` (0..=1) of a triple.
fn take_share(t: &mut Taken, share: f64) -> Taken {
    if !(share > 0.0) {
        return Taken::default();
    }
    if share >= 1.0 {
        return std::mem::take(t);
    }
    let out = Taken { organic: t.organic * share, mineral: t.mineral * share, energy: t.energy * share };
    t.organic -= out.organic;
    t.mineral -= out.mineral;
    t.energy -= out.energy;
    out
}

fn add(t: &mut Taken, o: Taken) {
    t.organic += o.organic;
    t.mineral += o.mineral;
    t.energy += o.energy;
}

/// To the litter: the organic booked, the mineral to the site pools (the webmodel's litter
/// keeps none), the energy dropped (no energy ledger).
fn litter(out: &mut Flows, t: Taken) {
    out.to_litter += t.organic;
    out.mineral_to_pools += t.mineral;
}

/// **One step of a zone's fungus**: rules 1 to 4 on the pool, then rule 6 on the store and
/// the troops. `n_t` and `e_t` are the glowcap's tissue mineral and energy per unit.
pub fn step(c: &MyceliumConfig, n_t: f64, e_t: f64, f: &mut Fungus, r: Read) -> Flows {
    let mut out = Flows::default();
    let dt = r.dt.max(0.0);
    let w = r.wet.clamp(0.0, 1.0);
    let m = f.myc.organic.max(0.0);
    if m > 0.0 {
        let k = c.capacity(r.litter, r.dead_wood, r.dark, r.area_m2);
        let fruit_ok = f.store.organic < f.store_cap(c);
        // ---- the wants (rule 2)
        let upkeep = c.upkeep_per_s * m * dt;
        let grow = if k > m { c.growth_per_s * w * m * (1.0 - m / k) * dt } else { 0.0 }.max(0.0);
        let fruit = if fruit_ok { c.fruit_per_s * w * m * dt } else { 0.0 }.max(0.0);
        // ---- what pays them: the seep (rule 3), then the zone's food
        let seep_max = (c.seep_per_s * r.dark.max(0.0) * w * m * dt).max(0.0);
        let pools = r.litter.max(0.0) + r.dead_wood.max(0.0);
        let s_max = (c.uptake_per_s * w * m * dt).min(0.5 * pools).max(0.0);
        let yld = c.food_yield.clamp(0.0, 1.0);
        let avail = seep_max + yld * s_max;
        let up = upkeep.min(avail);
        let mut rest = avail - up;
        let mut g = grow.min(rest);
        rest -= g;
        let mut fr = fruit.min(rest);
        // Tissue's mineral: the seep's, then the site pools' (the litter's is in them). Fruit
        // gives way first.
        if n_t > 0.0 {
            let t_max = seep_max + r.mineral.max(0.0) / n_t;
            if g + fr > t_max {
                fr = (t_max - g).max(0.0);
                g = g.min(t_max);
            }
        }
        // ---- losses (rules 2 and 4)
        let mut starve = upkeep - up;
        let drying = if w < c.dry_below && c.dry_below > 0.0 { (c.dry_death_per_s + c.sun_death_per_s * r.sun.max(0.0)) * (1.0 - w / c.dry_below) * m * dt } else { 0.0 };
        let over = if m > k { (c.over_death_per_s * (m - k) * dt).min(m - k) } else { 0.0 };
        let mut died = (drying + over).max(0.0);
        if starve + died > m {
            let s = m / (starve + died);
            starve *= s;
            died = m - starve;
        }
        // A losing pool under one face's floor per network dies whole.
        let floor = c.gone_per_m2 * r.face_m2 * f.networks();
        let gone = g - starve - died < 0.0 && m + g - starve - died < floor;
        if gone {
            g = 0.0;
            fr = 0.0;
            died = (m - starve).max(0.0);
        }
        let need = up + g + fr;
        let seep = seep_max.min(need);
        let s = if yld > 0.0 { ((need - seep) / yld).clamp(0.0, s_max) } else { 0.0 };
        let (tl, tw) = if pools > 0.0 {
            let l = s * r.litter.max(0.0) / pools;
            (l, s - l)
        } else {
            (0.0, 0.0)
        };
        // ---- apply
        out.take_litter = tl;
        out.take_wood = tw;
        out.seep = seep;
        let built = g + fr;
        out.respired += (s + seep - built).max(0.0);
        out.mineral_to_pools += n_t * seep;
        out.mineral_from_pools += n_t * built;
        let lost = starve + died;
        if lost > 0.0 {
            let share = if gone || lost >= f.myc.organic { 1.0 } else { lost / f.myc.organic };
            let o = take_share(&mut f.myc, share);
            let f_resp = if o.organic > 0.0 { (starve / o.organic).min(1.0) } else { 0.0 };
            let resp = Taken { organic: o.organic * f_resp, mineral: o.mineral * f_resp, energy: o.energy * f_resp };
            out.respired += resp.organic;
            out.myc_respired += resp.organic;
            out.mineral_to_pools += resp.mineral;
            let dead = Taken { organic: o.organic - resp.organic, mineral: o.mineral - resp.mineral, energy: o.energy - resp.energy };
            out.myc_to_litter += dead.organic;
            litter(&mut out, dead);
        }
        if g > 0.0 {
            add(&mut f.myc, Taken { organic: g, mineral: n_t * g, energy: e_t * g });
            out.grown = g;
        }
        if fr > 0.0 {
            add(&mut f.store, Taken { organic: fr, mineral: n_t * fr, energy: e_t * fr });
            out.fruited = fr;
        }
        if !(f.myc.organic > 0.0) {
            // Float dust: nothing lives.
            let dust = std::mem::take(&mut f.myc);
            out.mineral_to_pools += dust.mineral.max(0.0);
        }
    }
    // ---- caps on drying ground (rule 6)
    if f.caps.organic > 0.0 && w < c.dry_below && c.dry_below > 0.0 {
        let share = ((c.dry_death_per_s + c.sun_death_per_s * r.sun.max(0.0)) * (1.0 - w / c.dry_below) * c.cap_dry_factor * dt).clamp(0.0, 1.0);
        let o = take_share(&mut f.caps, share);
        out.caps_to_litter += o.organic;
        litter(&mut out, o);
    }
    flush(c, f, w, dt, &mut out);
    out
}

/// **Rule 6** (and the pool's death): the wet spell, the store's spill over its cap, the
/// flush, and the troops' rise, life and fade.
fn flush(c: &MyceliumConfig, f: &mut Fungus, w: f64, dt: f64, out: &mut Flows) {
    if !(f.myc.organic > 0.0) {
        // Dead: the store and the caps to the litter, the troops gone.
        let s = std::mem::take(&mut f.store);
        out.store_to_litter += s.organic;
        litter(out, s);
        let k = std::mem::take(&mut f.caps);
        out.caps_to_litter += k.organic;
        litter(out, k);
        f.troop = None;
        f.wet_s = 0.0;
        return;
    }
    if w >= c.flush_wet {
        f.wet_s += dt;
    } else if w < c.dry_below {
        f.wet_s = 0.0;
    }
    let cap = f.store_cap(c);
    if f.store.organic > cap && f.store.organic > 0.0 {
        let share = (f.store.organic - cap) / f.store.organic;
        let o = take_share(&mut f.store, share);
        out.store_to_litter += o.organic;
        litter(out, o);
    }
    if f.troop.is_none() && cap > 0.0 && f.store.organic >= cap * (1.0 - 1e-12) && f.wet_s >= c.flush_wet_s {
        f.flushes += 1;
        f.troop = Some(Troop { peak: f.store.organic, age_s: 0.0 });
    }
    let Some(tr) = f.troop.as_mut() else { return };
    let (a0, a1) = (tr.age_s, tr.age_s + dt);
    tr.age_s = a1;
    if c.troop_rise_s > 0.0 && a0 < c.troop_rise_s {
        let share = (a1.min(c.troop_rise_s) - a0) / c.troop_rise_s;
        let want = (tr.peak * share).min(f.store.organic);
        if want > 0.0 {
            let o = take_amount(&mut f.store, want);
            out.caps_built += o.organic;
            add(&mut f.caps, o);
        }
    } else if !(c.troop_rise_s > 0.0) && a0 == 0.0 {
        let want = tr.peak.min(f.store.organic);
        let o = take_amount(&mut f.store, want);
        out.caps_built += o.organic;
        add(&mut f.caps, o);
    }
    let end_fade = c.troop_life_s + c.troop_fade_s;
    if a1 > c.troop_life_s && f.caps.organic > 0.0 {
        let share = if a1 >= end_fade || !(c.troop_fade_s > 0.0) {
            1.0
        } else {
            let fading = (a1 - a0.max(c.troop_life_s)) / c.troop_fade_s;
            (tr.peak * fading / f.caps.organic).min(1.0)
        };
        let o = take_share(&mut f.caps, share);
        out.caps_to_litter += o.organic;
        litter(out, o);
    }
    if a1 >= c.troop_rise_s && !(f.caps.organic > 1e-15) {
        // Gone: eaten or faded. What dust is left goes to the litter.
        f.troop = None;
        let o = std::mem::take(&mut f.caps);
        out.caps_to_litter += o.organic;
        litter(out, o);
    }
}

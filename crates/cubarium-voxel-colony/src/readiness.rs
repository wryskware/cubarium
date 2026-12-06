//! **Is this world ready for colonists?** (SUMMON-READY; Wrysk, 2026-10-22: "once a world is
//! advanced enough, you get the option to summon colonists"; 2026-10-24: "C was the plan" — the
//! summon unlocks once a world passes a readiness check, on any grown or saved world; the meat
//! comes from hunting, not carrion.) A pure read of the three layers, no write.
//!
//! **The rule** (`fauna.settlement.landing.ready`, [`ReadyKnobs`]). For a landing site, the food
//! in reach (within `reach_m`, horizontally, the short way round the world) must feed the party
//! for `days` world days once its provisions are gone — the provisions are not counted:
//! - **the need**: the party's meat for a day, [`crate::provisions_per_colonist`] (the
//!   colonist's awake upkeep over `DayClock::day_s`, at its meat yield, the same sizing as the
//!   landing's provisions) × the party × `days`;
//! - **prey**: `prey_take` of the organic matter ([`Animal::organic`], what a kill pools as
//!   carrion) of every body in reach a colonist can hunt ([`huntable`]): one it can hunt at all
//!   ([`crate::quarry::can_hunt`]: any other lineage's, not a flyer, and with a body of at least
//!   `prey_min_body_share` of the colonist's adult body), not one whose lineage hunts the
//!   colonist's (its pack would answer too), and one a newcomer would take on alone
//!   ([`crate::quarry::newcomer_takes`]: the offer rule's fight estimate for one unarmed,
//!   unhurt colonist at normal dots and middling temperament, within its danger allowance), so
//!   the meat counted is meat the colonists would go and get. The Hunt job has no feasibility
//!   test of its own (it designates any live animal and asks the strike machine each tick), so
//!   the rule is the body's (SUMMON-2). Carcasses lying about never count (meat from hunting,
//!   10-24);
//! - **fruit**: what hangs in reach now plus what the plants there are expected to set within
//!   the `days` horizon at their own rates (SUMMON-2, [`stand_fruit`], [`face_fruit`]): a
//!   fruiting stand's current crop still to make and its next crops on the species' cycle
//!   (rest, flowering, hang), each at the unvisited set (`pollination_floor` of `fruit_cap`;
//!   the crop in flower now at its visits so far); a latticevine face's long-run rate
//!   (`fruit_per_face_s` at its unvisited floor) over the horizon while its vine is not
//!   dormant. Counted at the colonist's fruit yield against its meat yield (meat-equivalent);
//! - **born here**: across every huntable body in the world, including those outside the
//!   site's reach, at least `born_share` must have been born here rather than placed.
//!   [`Animal::reproduction`]'s `native` flag covers live births and hatchlings; `mother`
//!   does not cover hatchlings and can be set on placed calves. An empty herd has share 0;
//!   a threshold of 0 disables this gate (SUMMON-GROWN, Wrysk, 2026-10-25; interim 0.5);
//! - **ready** while prey ≥ `prey_share` × need, fruit ≥ `fruit_share` × need, prey + fruit ≥
//!   need, and the born share meets its threshold. Food shortfalls are in world days of the
//!   party's food; the born shortfall is a fraction of the world's huntable bodies.
//!
//! **The site** ([`report`]): the best of a square grid of candidate columns `site_step_m`
//! apart over the world's dry land (a support face with no free water on it, the top solid of
//! its column) and clear of the packs (none within `pack_clear_m` of a pack's den or of any
//! pack member, SUMMON-2): the one whose worst part is furthest along (the smallest of have ÷
//! want over the three), first in scan order on a tie. A summon lands its party there.

use cubarium_voxel::World;
use cubarium_voxel_fauna::{Animal, Fauna, FaunaConfig, Food, Founder, ReadyKnobs};
use cubarium_voxel_flora::{CoveredFace, CropPhase, Flora, SpeciesConfig, Stand, VineConfig};
use serde::{Deserialize, Serialize};

/// A part of the readiness check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// Huntable prey in reach.
    Prey,
    /// Fruit in reach.
    Fruit,
    /// Prey and fruit together against the whole need.
    Food,
    /// Too few of the world's huntable bodies were born here.
    Born,
    /// No dry land to land on.
    Site,
    /// Dry land, but all of it near a pack's den or its members (SUMMON-2).
    Pack,
}

/// One part that falls short, in meat-equivalent organic units and in world days of the
/// party's food. For `Born`, `have` and `want` are fractions, and the day fields are zero.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shortfall {
    pub part: Part,
    /// What the reach holds of it (the world-wide born fraction for `Born`).
    pub have: f64,
    /// What the rule asks of it.
    pub want: f64,
    /// `have` in world days of the party's food.
    pub have_days: f64,
    /// `want` in world days of the party's food.
    pub want_days: f64,
}

/// **The readiness report** (module note) at its best site.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Readiness {
    /// Whether a summon may land now.
    pub ready: bool,
    /// The landing point, metres (the site's top face, its column's centre); none without dry
    /// land.
    pub site: Option<[f64; 3]>,
    /// The party the check fed.
    pub party: u32,
    /// The party's meat for one world day, organic units.
    pub per_day: f64,
    /// What the reach must hold: `per_day × days`.
    pub need: f64,
    /// Prey counted (`prey_take` of the standing meat), organic units.
    pub prey: f64,
    /// The standing meat of the huntable bodies in reach, organic units.
    pub prey_standing: f64,
    /// Huntable bodies in reach.
    pub prey_animals: u32,
    /// Huntable bodies born here, across the whole world, including outside reach.
    #[serde(default)]
    pub born_animals: u32,
    /// All huntable bodies in the world, including outside reach.
    #[serde(default)]
    pub huntable_animals: u32,
    /// Least born fraction asked of the world's huntable bodies, 0..1.
    #[serde(default)]
    pub born_share: f64,
    /// Fruit counted over the days, meat-equivalent organic units.
    pub fruit: f64,
    /// The fruit hanging in reach now, organic units.
    pub fruit_standing: f64,
    /// `prey + fruit` in world days of the party's food.
    pub days_held: f64,
    /// The reach, metres, and the days asked, as the knobs said.
    pub reach_m: f64,
    pub days: f64,
    /// Candidate sites left out for a pack near them (SUMMON-2), and the clearance asked.
    #[serde(default)]
    pub pack_excluded: u32,
    #[serde(default)]
    pub pack_clear_m: f64,
    /// The parts that fall short (empty when ready).
    pub short: Vec<Shortfall>,
}

impl Readiness {
    /// **Why not, in plain words** (empty when ready): the parts that fall short, with what
    /// they hold and what the check asks, in days of the party's food.
    pub fn why(&self) -> String {
        if self.ready {
            return String::new();
        }
        let r = self.reach_m;
        let mut parts = Vec::new();
        for s in &self.short {
            parts.push(match s.part {
                Part::Site => "there is no dry land to land on".to_string(),
                Part::Pack => format!("every landing site is within {:.0} m of a Veilhound den or pack", self.pack_clear_m),
                Part::Prey => format!("too little prey to hunt within {r:.0} m ({:.1} of the {:.1} days of food it should give)", s.have_days, s.want_days),
                Part::Fruit => format!("too little fruit within {r:.0} m ({:.2} of the {:.2} days of food it should give)", s.have_days, s.want_days),
                Part::Food => format!("too little food within {r:.0} m ({:.1} of {:.1} days for {} colonists)", s.have_days, s.want_days, self.party),
                Part::Born => format!("the herds are still the founders ({} of {} huntable animals born here; {:.0}% needed)", self.born_animals, self.huntable_animals, 100.0 * self.born_share),
            });
        }
        let mut text = String::from("Not ready for colonists yet: ");
        text.push_str(&parts.join("; "));
        text.push('.');
        text
    }
}

/// Whether body `a` is one a colonist can hunt (module note): one it can hunt at all
/// ([`crate::quarry::can_hunt`]: not a colonist, not a flyer, its body at least
/// `prey_min_body_share` of the colonist's adult body), not of a lineage that hunts colonists,
/// and one a newcomer would take on alone ([`crate::quarry::newcomer_takes`]).
pub fn huntable(config: &FaunaConfig, a: &Animal) -> bool {
    crate::quarry::can_hunt(config, a)
        && !a.founder.is_some_and(|f| config.founder(f).active_hunter().is_some_and(|h| h.hunts(Founder::Colonist)))
        && crate::quarry::newcomer_takes(config, a)
}

/// **The fruit stand `s` hangs now plus what it is expected to set within `horizon_s`** (module
/// note, SUMMON-2), organic units: the hanging fruit, the crop's set still to make, and for an
/// adult stand of a fruiting species each crop that sets within the horizon on the species'
/// cycle — the crop in flower at its visits so far when its flowers close, then one every
/// `fruit_rest_s + flower_s + fruit_drop_s` (the uneaten cycle; the rest at the species'
/// mean), each at the unvisited set `pollination_floor · fruit_cap`. What the reserve can pay
/// is not modelled.
pub fn stand_fruit(sc: &SpeciesConfig, s: &Stand, horizon_s: f64) -> f64 {
    let now = s.fruit.max(0.0) + if s.crop.phase == CropPhase::Fruit { s.crop.to_make.max(0.0) } else { 0.0 };
    if !(sc.fruit_per_s > 0.0 && sc.fruit_cap > 0.0) || s.profile_stage < 1 || !(horizon_s > 0.0) {
        return now;
    }
    let share = |visits: f64| {
        let floor = sc.pollination_floor.clamp(0.0, 1.0);
        let got = if sc.pollination_visits > 0.0 { (visits / sc.pollination_visits).min(1.0) } else if visits > 0.0 { 1.0 } else { 0.0 };
        floor + (1.0 - floor) * got
    };
    let flower = sc.flower_s.max(0.0);
    let cycle = flower + sc.fruit_drop_s.max(0.0) + sc.fruit_rest_s.max(0.0);
    let (first, next) = match s.crop.phase {
        CropPhase::Fruit => (0.0, (sc.fruit_drop_s - s.fruit_age_s).max(0.0) + sc.fruit_rest_s.max(0.0) + flower),
        CropPhase::Flower => {
            let at = s.crop.flower_left_s.max(0.0);
            let set = if at <= horizon_s { share(f64::from(s.crop.visits)) * sc.fruit_cap } else { 0.0 };
            (set, at + cycle)
        }
        CropPhase::Idle => (0.0, s.fruit_rest_s.max(0.0) + flower),
    };
    let later = if next <= horizon_s {
        let more = if cycle > 0.0 { ((horizon_s - next) / cycle).floor() } else { 0.0 };
        (1.0 + more) * share(0.0) * sc.fruit_cap
    } else {
        0.0
    };
    now + first + later
}

/// **The fruit covered face `f` holds now plus what it is expected to set within `horizon_s`**
/// (module note, SUMMON-2), organic units: its beads, and while its vine is not dormant the
/// long-run set `fruit_per_face_s` at the unvisited floor over the horizon.
pub fn face_fruit(vc: &VineConfig, f: &CoveredFace, dormant: bool, horizon_s: f64) -> f64 {
    let now = f.fruit.max(0.0);
    if dormant || !vc.spur_cycle_s().is_finite() || !(horizon_s > 0.0) {
        return now;
    }
    now + vc.pollination_floor.clamp(0.0, 1.0) * vc.fruit_per_face_s.max(0.0) * horizon_s
}

/// A food source at `(x, z)` metres holding `amount` (as the check counts it).
#[derive(Clone, Copy)]
struct Source {
    x: f64,
    z: f64,
    amount: f64,
    standing: f64,
}

/// **The report for a party of `party`** at the best site (module note), with the knobs
/// `fauna.settlement.landing.ready`.
pub fn report(world: &World, flora: &Flora, fauna: &Fauna, party: u32) -> Readiness {
    let sites = candidates(world, fauna.config().settlement.landing.ready.site_step_m);
    best(world, flora, fauna, party, &sites)
}

/// **The report at one site** `at` (metres) for a party of `party`.
pub fn report_at(world: &World, flora: &Flora, fauna: &Fauna, party: u32, at: [f64; 3]) -> Readiness {
    best(world, flora, fauna, party, &[at])
}

/// The candidate landing points (module note): every `step_m` (at least one cell) in x and z,
/// the column's centre on its top solid where that is a dry support face. Metres.
pub fn candidates(world: &World, step_m: f64) -> Vec<[f64; 3]> {
    let c = world.config();
    let v = c.voxel_m;
    let step = if step_m.is_finite() && step_m > 0.0 { ((step_m / v).round() as u32).max(1) } else { 1 };
    let view = world.view();
    let mut out = Vec::new();
    let mut z = step / 2;
    while z < c.depth {
        let mut x = step / 2;
        while x < c.width {
            let xi = i64::from(x);
            if let Some(y) = view.surface_y(xi, z).filter(|&y| view.is_support(xi, y, z) && !(view.water_depth_m(xi, y, z) > 0.0)) {
                out.push([(f64::from(x) + 0.5) * v, f64::from(y + 1) * v, (f64::from(z) + 0.5) * v]);
            }
            x += step;
        }
        z += step;
    }
    out
}

fn best(world: &World, flora: &Flora, fauna: &Fauna, party: u32, sites: &[[f64; 3]]) -> Readiness {
    let config = fauna.config();
    let k: ReadyKnobs = config.settlement.landing.ready;
    let c = world.config();
    let v = c.voxel_m;
    let day_s = c.day.day_s();
    let days = k.days.max(0.0);
    let per_day = crate::provisions_per_colonist(config, day_s) * f64::from(party);
    let need = per_day * days;
    let take = k.prey_take.clamp(0.0, 1.0);
    let mut born_animals = 0;
    let prey: Vec<Source> = fauna
        .view()
        .animals
        .iter()
        .filter(|a| huntable(config, a))
        .map(|a| {
            born_animals += u32::from(a.reproduction.native);
            let m = a.organic().max(0.0);
            Source { x: a.pose.x, z: a.pose.z, amount: take * m, standing: m }
        })
        .collect();
    let huntable_animals = prey.len() as u32;
    let born_share = k.born_share.clamp(0.0, 1.0);
    let born_fraction = if huntable_animals > 0 { f64::from(born_animals) / f64::from(huntable_animals) } else { 0.0 };
    let born_short = (born_fraction < born_share).then_some(Shortfall { part: Part::Born, have: born_fraction, want: born_share, have_days: 0.0, want_days: 0.0 });
    // Fruit at the colonist's fruit yield over its meat yield.
    let phys = config.founder(Founder::Colonist);
    let (y_meat, y_fruit) = (phys.yield_by_food[Food::Carrion.index()], phys.yield_by_food[Food::Fruit.index()]);
    let worth = if y_meat > 0.0 { (y_fruit / y_meat).max(0.0) } else { 0.0 };
    let horizon_s = days * day_s;
    let fc = flora.config();
    let fv = flora.view();
    let mut fruit: Vec<Source> = fv
        .stands
        .iter()
        .filter_map(|s| {
            let amount = stand_fruit(fc.species(s.species), s, horizon_s);
            (amount > 0.0).then(|| Source { x: (f64::from(s.site.x) + 0.5) * v, z: (f64::from(s.site.z) + 0.5) * v, amount: amount * worth, standing: s.fruit.max(0.0) })
        })
        .collect();
    let vc = &fc.latticevine;
    fruit.extend(fv.cover.iter().filter_map(|f| {
        let dormant = fv.cover.vine(f.owner).is_none_or(|o| o.dormant);
        let amount = face_fruit(vc, f, dormant, horizon_s);
        (amount > 0.0).then(|| Source { x: (f64::from(f.face.x) + 0.5) * v, z: (f64::from(f.face.z) + 0.5) * v, amount: amount * worth, standing: f.fruit.max(0.0) })
    }));
    let wrap = c.wrap_m();
    let reach = k.reach_m.max(0.0);
    // Leave clearance around living Veilhounds and the dens they remember.
    let clear = k.pack_clear_m.max(0.0);
    let hounds = fauna.animals().iter().filter(|a| a.founder == Some(Founder::Chorister));
    let mut packs: Vec<(f64, f64)> = hounds.clone().filter_map(|a| fauna.den_of(a.id))
        .map(|den| ((f64::from(den.x) + 0.5) * v, (f64::from(den.z) + 0.5) * v)).collect();
    packs.extend(hounds.map(|a| (a.pose.x, a.pose.z)));
    let near_pack = |at: [f64; 3]| {
        packs.iter().any(|&(x, z)| {
            let (dx, dz) = wrap.delta((at[0], at[2]), (x, z));
            dx.hypot(dz) < clear
        })
    };
    let sum = |src: &[Source], at: [f64; 3]| -> (f64, f64, u32) {
        let mut out = (0.0, 0.0, 0);
        for s in src {
            let (dx, dz) = wrap.delta((at[0], at[2]), (s.x, s.z));
            if dx.hypot(dz) <= reach {
                out.0 += s.amount;
                out.1 += s.standing;
                out.2 += 1;
            }
        }
        out
    };
    let wants = [(Part::Prey, k.prey_share.clamp(0.0, 1.0) * need), (Part::Fruit, k.fruit_share.clamp(0.0, 1.0) * need), (Part::Food, need)];
    let ratio = |have: f64, want: f64| if want > 0.0 { have / want } else { f64::INFINITY };
    let mut chosen: Option<(f64, Readiness)> = None;
    let mut excluded = 0u32;
    for &at in sites {
        if near_pack(at) {
            excluded += 1;
            continue;
        }
        let (p, p_standing, p_n) = sum(&prey, at);
        let (f, f_standing, _) = sum(&fruit, at);
        let haves = [p, f, p + f];
        let score = wants.iter().zip(haves).map(|(&(_, want), have)| ratio(have, want)).fold(f64::INFINITY, f64::min);
        if chosen.as_ref().is_some_and(|(s, _)| *s >= score) {
            continue;
        }
        let in_days = |x: f64| if per_day > 0.0 { x / per_day } else { 0.0 };
        let short: Vec<Shortfall> = wants
            .iter()
            .zip(haves)
            .filter(|&(&(_, want), have)| have < want)
            .map(|(&(part, want), have)| Shortfall { part, have, want, have_days: in_days(have), want_days: in_days(want) })
            .chain(born_short)
            .collect();
        let r = Readiness {
            ready: short.is_empty(),
            site: Some(at),
            party,
            per_day,
            need,
            prey: p,
            prey_standing: p_standing,
            prey_animals: p_n,
            born_animals,
            huntable_animals,
            born_share,
            fruit: f,
            fruit_standing: f_standing,
            days_held: in_days(p + f),
            reach_m: reach,
            days,
            pack_excluded: 0,
            pack_clear_m: clear,
            short,
        };
        chosen = Some((score, r));
    }
    let part = if excluded > 0 { Part::Pack } else { Part::Site };
    chosen.map(|(_, r)| Readiness { pack_excluded: excluded, ..r }).unwrap_or(Readiness {
        ready: false,
        site: None,
        party,
        per_day,
        need,
        prey: 0.0,
        prey_standing: 0.0,
        prey_animals: 0,
        born_animals,
        huntable_animals,
        born_share,
        fruit: 0.0,
        fruit_standing: 0.0,
        days_held: 0.0,
        reach_m: reach,
        days,
        pack_excluded: excluded,
        pack_clear_m: clear,
        short: std::iter::once(Shortfall { part, have: 0.0, want: 0.0, have_days: 0.0, want_days: 0.0 }).chain(born_short).collect(),
    })
}

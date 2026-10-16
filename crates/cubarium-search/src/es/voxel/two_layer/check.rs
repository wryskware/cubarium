//! **A brain's check** (BRAIN-FIX step 4; `design/behaviour-ai-2026-10-11.md` §10.4,
//! "Readouts every check"): one lineage's brain beside its heuristic, on matched starts.
//!
//! - **Energy on matched seeds**: each seed's world founded once per arm from one seed, the
//!   lineage on its heuristic or on the brain, every other body as founded; the lineage's
//!   energy (bodies and stores) at the start and end, its deaths and bodies, and the share of
//!   its body-seconds with the eating latch on (whether the window gave it anything to win).
//! - **Holds**: from each arm's own intent records (the brain's hold, or the rules'), per
//!   intent the share of decision samples held, the holds that ended and their mean length,
//!   and the switches per body-minute.
//! - **Watchability** (PG-WATCH, Wrysk's "Score topic 6", B: a brain reaches the cube only
//!   after these and an MP4 beside the rules version): per arm the median and 10th
//!   percentile hold length, dithers per body-minute (A → B → A with B under
//!   `dither_window_s`), and the shares of awake body-seconds parked (under
//!   `parked_bl_per_s`) and idle (holding a rest-class intent, [`is_idle_intent`]). Thresholds
//!   are the lineage's `[<lineage>.pg.watch]` ([`WatchKnobs`]).
//! - **Diet and prey numbers** (topic 6, "prey switching"): per arm, what the lineage ate by
//!   food (each prey lineage's kills and carrion, each plant or pool food class) with its
//!   share by kills and by matter eaten, and every animal lineage's live body count at the
//!   start, each simulated minute and the end. Read from the fauna ledger's own counters
//!   (the hunt funnel's kills, `eaten_by_founder_food`, `eaten_carrion_by_founder_prey`).
//! - **Per-mode competence** on the lineage's staged scenes ([`super::scenes::competence`]),
//!   both arms on identical starts.
//!
//! - **The judge** (SCORE-V2, `design/handoffs/score-v2-2026-10-15.md`): beside the energy
//!   gain, each arm's lineage-level judge: its energy change in body references plus the
//!   life values of the lineage's own young born and minus those of its bodies that died, at
//!   the stage each died in ([`crate::es::voxel::pg::judge::LifeTally`], the lineage's
//!   `[<lineage>.pg.judge]` values). The kin shares are inside the lineage's sum (every
//!   relative is one of its bodies), so the check reads the sum, not a kin-weighted one.
//!
//! Readouts only: nothing here touches a training world, an optimizer or a random stream.

use std::collections::BTreeMap;

use cubarium_voxel_fauna::{FaunaLedger, Food, Founder};
use cubarium_voxel_sim::Sim;
use cubarium_voxel_sim::mode_scenes::{self, ModeScene};
use serde::Serialize;

use crate::es::voxel::EpisodeDriver;
use crate::es::voxel::pg::{JudgeKnobs, WatchKnobs};
use crate::es::voxel::pg::judge::LifeTally;

/// What a check runs (`--check-*` on `voxel-live-train`; the `brain_check` example).
#[derive(Clone, Debug, PartialEq)]
pub struct CheckSpec {
    /// Run a check after every this many generations (and on the starting centre).
    pub every: u32,
    /// The matched live seeds (founding seed bases).
    pub seeds: Vec<u64>,
    /// Simulated seconds per live arm.
    pub seconds: u64,
    /// The staged scenes' seeds.
    pub scene_seeds: Vec<u64>,
    /// Worker threads (one world or scene at a time each).
    pub threads: usize,
    /// PG-CHECK-HUNGRY (`--check-founded-fullness`): the checked lineage's stores at each
    /// live arm's start, as a fraction of capacity (reserve and stomach, as
    /// `two_layer_clone`'s `founded_fullness=`), split across [`CheckSpec::seeds`]: the
    /// `i`-th seed takes item `i mod n` ([`founded_fullness_of`]); a `None` item (`own`)
    /// keeps the founding's own stores. Both arms of a seed get the same, so pairs stay
    /// matched. Empty (the default): the founding's own stores, as before.
    pub founded_fullness: Vec<Option<f64>>,
}

/// Parse `--check-founded-fullness`: comma-separated fractions in `0..=1` or `own`
/// (`two_layer_clone`'s `founded_fullness=` form).
pub fn parse_founded_fullness(v: &str) -> Result<Vec<Option<f64>>, String> {
    v.split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(|x| match x {
            "own" => Ok(None),
            _ => x
                .parse::<f64>()
                .ok()
                .filter(|f| (0.0..=1.0).contains(f))
                .map(Some)
                .ok_or_else(|| format!("founded fullness: {x} is neither a fraction in 0..=1 nor `own`")),
        })
        .collect()
}

/// The fullness item for `seed` ([`CheckSpec::founded_fullness`]): the `i`-th of `seeds`
/// takes item `i mod n`; `None` with no list, an `own` item or a seed not in `seeds`.
pub fn founded_fullness_of(list: &[Option<f64>], seeds: &[u64], seed: u64) -> Option<f64> {
    if list.is_empty() {
        return None;
    }
    seeds.iter().position(|&s| s == seed).and_then(|i| list[i % list.len()])
}

/// Set every body of `f` in `sim` to `full` of its store capacity (reserve and stomach,
/// [`cubarium_voxel_fauna::Fauna::set_reserve_fraction`] and
/// [`cubarium_voxel_fauna::Fauna::set_arrival_stomach`]); the bodies set.
pub fn set_lineage_fullness(sim: &mut Sim, f: Founder, full: f64) -> usize {
    let ids: Vec<u64> = sim.fauna().view().animals.iter().filter(|a| a.founder == Some(f)).map(|a| a.id).collect();
    let fauna = sim.fauna_mut();
    ids.into_iter().filter(|&id| fauna.set_reserve_fraction(id, full) & fauna.set_arrival_stomach(id, full)).count()
}

/// One arm on one live seed.
#[derive(Clone, Debug, Serialize)]
pub struct LiveArm {
    pub seed: u64,
    /// The lineage's starting stores as a fraction of capacity
    /// ([`CheckSpec::founded_fullness`]); `None`: the founding's own.
    pub founded_fullness: Option<f64>,
    pub bodies_start: usize,
    pub bodies_end: usize,
    pub deaths: u64,
    pub energy_start: f64,
    pub energy_end: f64,
    /// The judge (SCORE-V2): the energy change in body references plus the life values of
    /// own young born, minus those of the bodies that died; and those parts.
    pub judge: f64,
    pub life_born: f64,
    pub life_lost: f64,
    pub births: usize,
    /// The share of the lineage's body-seconds with its eating latch on.
    pub hungry_share: f64,
    /// What the lineage ate over the arm, by food ([`diet`]).
    pub diet: Vec<DietItem>,
    /// The simulated seconds at which `numbers` were read: the start, each minute, the end.
    pub numbers_at_s: Vec<u64>,
    /// Every animal lineage's live founder bodies at `numbers_at_s` (lineages with no body
    /// at any of them left out).
    pub numbers: Vec<LineageCount>,
}

/// One food in a lineage's diet over an arm (or summed over a check's arms).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DietItem {
    /// A prey lineage's name (its kills and the carrion of its carcasses), `carrion` for
    /// carrion with no carcass record, or a non-animal food class's name (`foliage`,
    /// `litter`, `larva`, ...).
    pub food: String,
    /// Kills of that prey lineage by the lineage (zero for a food class).
    pub kills: u64,
    /// Raw organic matter withdrawn, before bite spillage: the unit the check's energy reads in.
    pub eaten: f64,
    /// This food's share of the lineage's kills, and of its matter eaten (each zero when
    /// the lineage killed or ate nothing; otherwise each sums to 1 over the diet).
    pub kill_share: f64,
    pub eaten_share: f64,
}

/// One lineage's live founder bodies over an arm.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LineageCount {
    pub lineage: String,
    pub counts: Vec<usize>,
}

/// One lineage's live founder bodies at the start and end, summed over a check's seeds.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LineageNumbers {
    pub lineage: String,
    pub start: usize,
    pub end: usize,
}

/// **Lineage `f`'s diet between two ledger readings**: per prey lineage its kills (the hunt
/// funnel's killed stage) and the raw carrion of that lineage's carcasses it ate; carrion
/// with no carcass record as `carrion`; every other food class it ate by name. Shares by
/// kills and by matter eaten, each summing to 1 when anything was killed or eaten.
pub fn diet(before: &FaunaLedger, after: &FaunaLedger, f: Founder) -> Vec<DietItem> {
    let i = f.index();
    let killed = cubarium_voxel_fauna::perception::KILLED;
    let mut items = Vec::new();
    let mut carrion_known = 0.0;
    for g in Founder::ALL {
        let kills = after.funnel[i][g.index()][killed].saturating_sub(before.funnel[i][g.index()][killed]);
        let eaten = (after.eaten_carrion_by_founder_prey[i][g.index()] - before.eaten_carrion_by_founder_prey[i][g.index()]).max(0.0);
        carrion_known += eaten;
        if kills > 0 || eaten > 0.0 {
            items.push(DietItem { food: g.name().to_string(), kills, eaten, ..Default::default() });
        }
    }
    for food in Food::ALL {
        let raw = (after.eaten_by_founder_food[i][food.index()] - before.eaten_by_founder_food[i][food.index()]).max(0.0);
        // Carrion already booked to a carcass's lineage is not counted twice; what is left
        // beyond the rounding of the same sums had no carcass record.
        let eaten = if food == Food::Carrion { raw - carrion_known } else { raw };
        if eaten > 1e-9 * raw {
            items.push(DietItem { food: food.name().to_string(), eaten, ..Default::default() });
        }
    }
    shares(&mut items);
    items
}

/// Fill each item's shares of the items' kills and matter eaten.
fn shares(items: &mut [DietItem]) {
    let kills: u64 = items.iter().map(|d| d.kills).sum();
    let eaten: f64 = items.iter().map(|d| d.eaten).sum();
    for d in items {
        d.kill_share = if kills > 0 { d.kills as f64 / kills as f64 } else { 0.0 };
        d.eaten_share = if eaten > 0.0 { d.eaten / eaten } else { 0.0 };
    }
}

/// Several arms' diets summed by food, shares recomputed.
fn sum_diets<'a>(diets: impl IntoIterator<Item = &'a [DietItem]>) -> Vec<DietItem> {
    let mut out: Vec<DietItem> = Vec::new();
    for d in diets.into_iter().flatten() {
        match out.iter_mut().find(|o| o.food == d.food) {
            Some(o) => {
                o.kills += d.kills;
                o.eaten += d.eaten;
            }
            None => out.push(DietItem { food: d.food.clone(), kills: d.kills, eaten: d.eaten, ..Default::default() }),
        }
    }
    shares(&mut out);
    out
}

/// Every lineage's live founder bodies, in [`Founder::ALL`] order.
pub fn lineage_counts(sim: &Sim) -> [usize; Founder::COUNT] {
    let mut n = [0; Founder::COUNT];
    for a in sim.fauna().view().animals {
        if let Some(g) = a.founder {
            n[g.index()] += 1;
        }
    }
    n
}

/// Several arms' numbers summed by lineage at their start and end.
fn sum_numbers<'a>(arms: impl IntoIterator<Item = &'a LiveArm>) -> Vec<LineageNumbers> {
    let mut out: Vec<LineageNumbers> = Vec::new();
    for c in arms.into_iter().flat_map(|a| &a.numbers) {
        let (start, end) = (c.counts.first().copied().unwrap_or(0), c.counts.last().copied().unwrap_or(0));
        match out.iter_mut().find(|o| o.lineage == c.lineage) {
            Some(o) => {
                o.start += start;
                o.end += end;
            }
            None => out.push(LineageNumbers { lineage: c.lineage.clone(), start, end }),
        }
    }
    out
}

/// One intent's holds in one arm.
#[derive(Clone, Debug, Default, Serialize)]
pub struct IntentHolds {
    pub intent: String,
    /// Share of the lineage's decision samples that held it.
    pub share: f64,
    /// Holds of it that ended inside the run, and their mean length, seconds.
    pub ended: usize,
    pub mean_hold_s: f64,
}

/// One arm's holds over every live seed.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Holds {
    pub decision_samples: usize,
    pub switches_per_body_min: f64,
    pub intents: Vec<IntentHolds>,
    /// **Watchability** (PG-WATCH, Wrysk's "Score topic 6"; [`WatchKnobs`]). Holds that
    /// began and ended inside the arm (a hold already running at the arm's start is left
    /// out: its length is unknown), every intent pooled: their count, and the median and
    /// 10th percentile of their length, seconds (NaN with none).
    pub holds_measured: usize,
    pub hold_median_s: f64,
    pub hold_p10_s: f64,
    /// Returns to the intent held just before, after a hold in between shorter than
    /// `dither_window_s` (A → B → A, B short), per body-minute (the switches' denominator).
    pub dithers_per_body_min: f64,
    /// Awake body-seconds (not asleep, not riding a host), sampled once a simulated second.
    pub awake_body_s: f64,
    /// Shares of the awake body-seconds that were **parked** (mean ground speed over the
    /// second under `parked_bl_per_s` of the body's length) and **idle** (holding one of
    /// `idle_intents`).
    pub parked_share: f64,
    pub idle_share: f64,
    /// The menu's intents that count as idle ([`is_idle_intent`]).
    pub idle_intents: Vec<String>,
}

/// **Which intents count as idle** for the watchability readout: the rest class (`rest`,
/// `den`, `roost`), whose purpose is the sleep they lead to. Awake time held in one is a
/// body neither sleeping nor doing anything a viewer reads as purpose (walking home to the
/// den included). Still but purposeful intents (ambush, feed, graze, watch, guard, groom)
/// are not idle; their stillness shows in the parked share instead.
pub fn is_idle_intent(name: &str) -> bool {
    matches!(name, "rest" | "den" | "roost")
}

/// Linear-interpolated quantile `q` of `sorted` (ascending); NaN when empty.
fn quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let x = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let (lo, hi) = (x.floor() as usize, x.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (x - lo as f64)
}

/// One scene's competence, both arms.
#[derive(Clone, Debug, Serialize)]
pub struct SceneCheck {
    pub scene: &'static str,
    pub intent: &'static str,
    pub heuristic: f64,
    pub brain: f64,
    pub mode_share_heuristic: f64,
    pub mode_share_brain: f64,
}

/// One check of one lineage's brain.
#[derive(Clone, Debug, Serialize)]
pub struct CheckReport {
    pub lineage: String,
    pub generation: u32,
    pub heuristic: Vec<LiveArm>,
    pub brain: Vec<LiveArm>,
    /// Mean over the matched seeds of the lineage's energy change per starting body, each
    /// arm, and the brain's minus the heuristic's (paired by seed): the "beats its
    /// heuristic" read.
    pub gain_per_body_heuristic: f64,
    pub gain_per_body_brain: f64,
    pub gain_per_body_brain_minus_heuristic: f64,
    /// The same read on the judge (SCORE-V2, body references per starting body): what
    /// "beats its heuristic" means from SCORE-V2 on.
    pub judge_per_body_heuristic: f64,
    pub judge_per_body_brain: f64,
    pub judge_per_body_brain_minus_heuristic: f64,
    pub deaths_heuristic: u64,
    pub deaths_brain: u64,
    pub holds_heuristic: Holds,
    pub holds_brain: Holds,
    /// The lineage's diet summed over the matched seeds, each arm ([`diet`]): the topic 6
    /// watch on a brain overeating one prey.
    pub diet_heuristic: Vec<DietItem>,
    pub diet_brain: Vec<DietItem>,
    /// Every animal lineage's live founder bodies at each arm's start and end, summed over
    /// the matched seeds (per-minute counts are on each [`LiveArm`]).
    pub numbers_heuristic: Vec<LineageNumbers>,
    pub numbers_brain: Vec<LineageNumbers>,
    pub scenes: Vec<SceneCheck>,
    /// Seeds or scenes the founding refused, with the reason.
    pub skipped: Vec<String>,
    pub wall_s: f64,
}

fn lineage(sim: &Sim, f: Founder) -> (usize, f64, u64) {
    let v = sim.fauna().view();
    let body: f64 = v.animals.iter().filter(|a| a.founder == Some(f)).map(|a| a.body).sum();
    let energy = body + crate::es::voxel::live::balance::stores(v.animals, sim.fauna().config(), f);
    let deaths = v.ledger.deaths_by_founder_cause[f.index()].iter().sum();
    (v.animals.iter().filter(|a| a.founder == Some(f)).count(), energy, deaths)
}

/// One body's running hold.
#[derive(Clone, Copy, Debug)]
struct Running {
    held: u8,
    /// The tick the tally first saw it held.
    since: u64,
    /// It was already held when the arm started (its length is unknown).
    censored: bool,
    /// The intent this body held before it, if the tally saw that hold end.
    before: Option<u8>,
}

/// Per-body hold bookkeeping across one arm. The counting reads plain samples
/// ([`HoldTally::sample`], [`HoldTally::second`]), so it is tested on hand-made sequences;
/// [`HoldTally::observe`] feeds it from a world.
#[derive(Default)]
struct HoldTally {
    samples: Vec<usize>,
    ended: Vec<usize>,
    ended_s: Vec<f64>,
    switches: usize,
    body_seconds: f64,
    current: BTreeMap<u64, Running>,
    /// The arm's first tick: a hold that began before it is censored.
    start: u64,
    /// Lengths of the holds that began and ended inside the arm, seconds.
    lengths_s: Vec<f64>,
    dithers: usize,
    awake_s: f64,
    parked_s: f64,
    idle_s: f64,
    /// Per body over the current second: its summed speed in body lengths a second, and the
    /// awake ticks summed.
    speed: BTreeMap<u64, (f64, u32)>,
}

impl HoldTally {
    fn new(menu: usize) -> HoldTally {
        HoldTally { samples: vec![0; menu], ended: vec![0; menu], ended_s: vec![0.0; menu], ..Default::default() }
    }

    /// One decision sample of body `id` at tick `now`: it holds `held`, whose hold began at
    /// tick `began` (the intent record's own `since_tick`, read only to tell whether the
    /// first hold seen ran from before the arm).
    fn sample(&mut self, id: u64, held: u8, began: u64, now: u64, watch: &WatchKnobs) {
        let hz = f64::from(cubarium_voxel_fauna::TICK_HZ);
        if let Some(s) = self.samples.get_mut(usize::from(held)) {
            *s += 1;
        }
        match self.current.get(&id).copied() {
            Some(r) if r.held != held => {
                self.switches += 1;
                let len_s = now.saturating_sub(r.since) as f64 / hz;
                if let (Some(n), Some(t)) = (self.ended.get_mut(usize::from(r.held)), self.ended_s.get_mut(usize::from(r.held))) {
                    *n += 1;
                    *t += len_s;
                }
                if !r.censored {
                    self.lengths_s.push(len_s);
                    if r.before == Some(held) && len_s < watch.dither_window_s {
                        self.dithers += 1;
                    }
                }
                self.current.insert(id, Running { held, since: now, censored: false, before: Some(r.held) });
            }
            Some(_) => {}
            None => {
                self.current.insert(id, Running { held, since: now, censored: began < self.start, before: None });
            }
        }
    }

    /// One awake tick of body `id` at ground speed `bl_per_s` (its own lengths a second).
    fn tick_speed(&mut self, id: u64, bl_per_s: f64) {
        let e = self.speed.entry(id).or_default();
        e.0 += bl_per_s;
        e.1 += 1;
    }

    /// One body at a once-a-second sample: whether it is awake and whether its held intent
    /// is idle. Parked is read from its awake ticks since the last sample.
    fn second(&mut self, id: u64, awake: bool, idle: bool, watch: &WatchKnobs) {
        let (sum, n) = self.speed.remove(&id).unwrap_or((0.0, 0));
        if !awake {
            return;
        }
        self.awake_s += 1.0;
        if n == 0 || sum / f64::from(n) < watch.parked_bl_per_s {
            self.parked_s += 1.0;
        }
        if idle {
            self.idle_s += 1.0;
        }
    }

    fn observe(&mut self, sim: &Sim, f: Founder, watch: &WatchKnobs) {
        let fauna = sim.fauna();
        let now = fauna.tick();
        let cfg = fauna.config();
        for a in fauna.view().animals.iter().filter(|a| a.founder == Some(f)) {
            if awake(a) {
                let length = cubarium_voxel_fauna::body_of(cfg, a).map_or(f.manifest().body_length_m, |b| b.length_m);
                self.tick_speed(a.id, if length > 0.0 { a.speed_m_s / length } else { 0.0 });
            }
            if a.intent.sample_tick == now {
                self.sample(a.id, a.intent.held, a.intent.since_tick, now, watch);
            }
        }
    }

    /// The once-a-second sample over the lineage's bodies.
    fn observe_second(&mut self, sim: &Sim, f: Founder, menu: &cubarium_voxel_fauna::Menu, watch: &WatchKnobs) {
        for a in sim.fauna().view().animals.iter().filter(|a| a.founder == Some(f)) {
            let idle = is_idle_intent(menu.name(usize::from(a.intent.held)));
            self.second(a.id, awake(a), idle, watch);
        }
    }

    /// Add another arm's tally (the running holds are per arm and not carried).
    fn merge(&mut self, o: HoldTally) {
        for k in 0..self.samples.len().min(o.samples.len()) {
            self.samples[k] += o.samples[k];
            self.ended[k] += o.ended[k];
            self.ended_s[k] += o.ended_s[k];
        }
        self.switches += o.switches;
        self.body_seconds += o.body_seconds;
        self.lengths_s.extend(o.lengths_s);
        self.dithers += o.dithers;
        self.awake_s += o.awake_s;
        self.parked_s += o.parked_s;
        self.idle_s += o.idle_s;
    }

    fn finish(&self, menu: &cubarium_voxel_fauna::Menu) -> Holds {
        let total: usize = self.samples.iter().sum();
        let per_min = |n: usize| if self.body_seconds > 0.0 { n as f64 / (self.body_seconds / 60.0) } else { 0.0 };
        let mut lengths = self.lengths_s.clone();
        lengths.sort_by(f64::total_cmp);
        let of_awake = |x: f64| if self.awake_s > 0.0 { x / self.awake_s } else { f64::NAN };
        Holds {
            decision_samples: total,
            switches_per_body_min: per_min(self.switches),
            intents: (0..menu.named.len())
                .map(|k| IntentHolds {
                    intent: menu.name(k).to_string(),
                    share: if total > 0 { self.samples[k] as f64 / total as f64 } else { 0.0 },
                    ended: self.ended[k],
                    mean_hold_s: if self.ended[k] > 0 { self.ended_s[k] / self.ended[k] as f64 } else { 0.0 },
                })
                .collect(),
            holds_measured: lengths.len(),
            hold_median_s: quantile(&lengths, 0.5),
            hold_p10_s: quantile(&lengths, 0.1),
            dithers_per_body_min: per_min(self.dithers),
            awake_body_s: self.awake_s,
            parked_share: of_awake(self.parked_s),
            idle_share: of_awake(self.idle_s),
            idle_intents: menu.named.iter().filter(|o| is_idle_intent(o.name)).map(|o| o.name.to_string()).collect(),
        }
    }
}

/// Awake for the watchability readouts: not asleep and not riding a host.
fn awake(a: &cubarium_voxel_fauna::Animal) -> bool {
    a.state != cubarium_voxel_fauna::State::Asleep && a.attached.is_none()
}

/// Run one arm on one founded world: the lineage on `driver` (its heuristic when `None`).
#[allow(clippy::too_many_arguments)]
fn live_arm(
    mut sim: Sim,
    seed: u64,
    founded_fullness: Option<f64>,
    f: Founder,
    driver: Option<&EpisodeDriver>,
    seconds: u64,
    judge: &JudgeKnobs,
    watch: &WatchKnobs,
    holds: &mut HoldTally,
) -> LiveArm {
    let menu = cubarium_voxel_fauna::menu_of(f);
    holds.start = sim.fauna().tick();
    if let Some(d) = driver {
        crate::es::voxel::live::install_centres(sim.fauna_mut(), &[(f, d.clone())]);
    }
    let (bodies_start, energy_start, deaths_start) = lineage(&sim, f);
    let mut life = LifeTally::default();
    life.observe(&sim, f, judge);
    let ledger_start = *sim.fauna().view().ledger;
    let mut numbers_at_s = vec![0];
    let mut counts = vec![lineage_counts(&sim)];
    let hz = u64::from(cubarium_voxel_fauna::TICK_HZ);
    let (mut hungry, mut present) = (0usize, 0usize);
    for t in 0..seconds * hz {
        sim.step();
        holds.observe(&sim, f, watch);
        life.observe(&sim, f, judge);
        let s = (t + 1) / hz;
        if (t + 1) % hz == 0 && s % 60 == 0 && s < seconds {
            numbers_at_s.push(s);
            counts.push(lineage_counts(&sim));
        }
        if t % hz == 0 {
            holds.observe_second(&sim, f, menu, watch);
            for a in sim.fauna().view().animals.iter().filter(|a| a.founder == Some(f)) {
                present += 1;
                hungry += usize::from(a.eating);
            }
        }
    }
    holds.body_seconds += present as f64;
    let (bodies_end, energy_end, deaths_end) = lineage(&sim, f);
    numbers_at_s.push(seconds);
    counts.push(lineage_counts(&sim));
    let numbers = Founder::ALL
        .into_iter()
        .filter(|g| counts.iter().any(|c| c[g.index()] > 0))
        .map(|g| LineageCount { lineage: g.name().to_string(), counts: counts.iter().map(|c| c[g.index()]).collect() })
        .collect();
    LiveArm {
        seed,
        founded_fullness,
        bodies_start,
        bodies_end,
        deaths: deaths_end.saturating_sub(deaths_start),
        energy_start,
        energy_end,
        judge: (energy_end - energy_start) / f.manifest().body_reference + life.net(),
        life_born: life.born,
        life_lost: life.lost,
        births: life.births,
        hungry_share: if present > 0 { hungry as f64 / present as f64 } else { 0.0 },
        diet: diet(&ledger_start, sim.fauna().view().ledger, f),
        numbers_at_s,
        numbers,
    }
}

/// **Check `driver` against `f`'s heuristic.** `found(seed)` founds one live world (the
/// caller's training world; `Err` for a refused seed), called once per arm and seed.
pub fn check(
    f: Founder,
    driver: &EpisodeDriver,
    generation: u32,
    spec: &CheckSpec,
    judge: &JudgeKnobs,
    watch: &WatchKnobs,
    found: &(dyn Fn(u64) -> Result<Sim, String> + Sync),
) -> CheckReport {
    let started = std::time::Instant::now();
    let menu = cubarium_voxel_fauna::menu_of(f);
    let mut skipped = Vec::new();
    // Live arms: every (seed, arm) on its own worker.
    let jobs: Vec<(u64, bool)> = spec.seeds.iter().flat_map(|&s| [(s, false), (s, true)]).collect();
    let runs: Vec<Result<(LiveArm, HoldTally), String>> = crate::es::voxel::live::trainer::parallel(jobs.clone(), spec.threads, |(seed, brain)| {
        let mut sim = found(seed)?;
        let full = founded_fullness_of(&spec.founded_fullness, &spec.seeds, seed);
        if let Some(full) = full {
            set_lineage_fullness(&mut sim, f, full);
        }
        let mut holds = HoldTally::new(menu.named.len());
        let arm = live_arm(sim, seed, full, f, brain.then_some(driver), spec.seconds, judge, watch, &mut holds);
        Ok((arm, holds))
    });
    let (mut h_arms, mut b_arms) = (Vec::new(), Vec::new());
    let (mut h_holds, mut b_holds) = (HoldTally::new(menu.named.len()), HoldTally::new(menu.named.len()));
    for ((seed, brain), r) in jobs.into_iter().zip(runs) {
        match r {
            Ok((arm, holds)) => {
                if brain { b_holds.merge(holds) } else { h_holds.merge(holds) }
                if brain { b_arms.push(arm) } else { h_arms.push(arm) }
            }
            Err(why) => skipped.push(format!("seed {seed} ({}): {why}", if brain { "brain" } else { "heuristic" })),
        }
    }
    let gain = |a: &LiveArm| (a.energy_end - a.energy_start) / a.bodies_start.max(1) as f64;
    let judged = |a: &LiveArm| a.judge / a.bodies_start.max(1) as f64;
    let judged_pairs: Vec<f64> = b_arms
        .iter()
        .filter_map(|b| h_arms.iter().find(|h| h.seed == b.seed).map(|h| judged(b) - judged(h)))
        .collect();
    let mean = |xs: Vec<f64>| if xs.is_empty() { f64::NAN } else { xs.iter().sum::<f64>() / xs.len() as f64 };
    let paired: Vec<f64> = b_arms
        .iter()
        .filter_map(|b| h_arms.iter().find(|h| h.seed == b.seed).map(|h| gain(b) - gain(h)))
        .collect();
    // Scenes: both arms on identical starts.
    let cfg = mode_scenes::Config::default();
    let scene_jobs: Vec<(ModeScene, u64)> = ModeScene::of(f).into_iter().flat_map(|m| spec.scene_seeds.iter().map(move |&s| (m, s))).collect();
    let got = crate::es::voxel::live::trainer::parallel(scene_jobs.clone(), spec.threads, |(m, s)| {
        Ok::<_, String>((super::scenes::competence(&cfg, m, s, None)?, super::scenes::competence(&cfg, m, s, Some(driver))?))
    });
    let mut scenes = Vec::new();
    for m in ModeScene::of(f) {
        let runs: Vec<_> = scene_jobs
            .iter()
            .zip(&got)
            .filter(|((sm, _), _)| *sm == m)
            .filter_map(|((_, s), r)| match r {
                Ok(v) => Some(v.clone()),
                Err(why) => {
                    skipped.push(format!("scene {} seed {s}: {why}", m.name()));
                    None
                }
            })
            .collect();
        scenes.push(SceneCheck {
            scene: m.name(),
            intent: m.intent(),
            heuristic: mean(runs.iter().map(|(h, _)| h.competence).collect()),
            brain: mean(runs.iter().map(|(_, b)| b.competence).collect()),
            mode_share_heuristic: mean(runs.iter().map(|(h, _)| h.mode_share).collect()),
            mode_share_brain: mean(runs.iter().map(|(_, b)| b.mode_share).collect()),
        });
    }
    CheckReport {
        lineage: f.name().to_string(),
        generation,
        gain_per_body_heuristic: mean(h_arms.iter().map(gain).collect()),
        gain_per_body_brain: mean(b_arms.iter().map(gain).collect()),
        gain_per_body_brain_minus_heuristic: mean(paired),
        judge_per_body_heuristic: mean(h_arms.iter().map(judged).collect()),
        judge_per_body_brain: mean(b_arms.iter().map(judged).collect()),
        judge_per_body_brain_minus_heuristic: mean(judged_pairs),
        deaths_heuristic: h_arms.iter().map(|a| a.deaths).sum(),
        deaths_brain: b_arms.iter().map(|a| a.deaths).sum(),
        diet_heuristic: sum_diets(h_arms.iter().map(|a| a.diet.as_slice())),
        diet_brain: sum_diets(b_arms.iter().map(|a| a.diet.as_slice())),
        numbers_heuristic: sum_numbers(&h_arms),
        numbers_brain: sum_numbers(&b_arms),
        heuristic: h_arms,
        brain: b_arms,
        holds_heuristic: h_holds.finish(menu),
        holds_brain: b_holds.finish(menu),
        scenes,
        skipped,
        wall_s: started.elapsed().as_secs_f64(),
    }
}

/// One compact console line for a check.
pub fn summary_line(r: &CheckReport) -> String {
    let scenes: Vec<String> = r.scenes.iter().map(|s| format!("{} {:.2}/{:.2}", s.intent, s.brain, s.heuristic)).collect();
    format!(
        "# check {} gen {}: gain/body brain {:+.5} heuristic {:+.5} (paired {:+.5}); judge/body brain {:+.4} heuristic {:+.4} (paired {:+.4}); deaths {}/{}; hungry {:.2}; switches/body-min {:.2}/{:.2}; {}; scenes brain/rules {}; diet brain [{}] rules [{}]; prey brain [{}] rules [{}]",
        r.lineage,
        r.generation,
        r.gain_per_body_brain,
        r.gain_per_body_heuristic,
        r.gain_per_body_brain_minus_heuristic,
        r.judge_per_body_brain,
        r.judge_per_body_heuristic,
        r.judge_per_body_brain_minus_heuristic,
        r.deaths_brain,
        r.deaths_heuristic,
        r.brain.iter().map(|a| a.hungry_share).sum::<f64>() / r.brain.len().max(1) as f64,
        r.holds_brain.switches_per_body_min,
        r.holds_heuristic.switches_per_body_min,
        watch_text(&r.holds_brain, &r.holds_heuristic),
        scenes.join(", "),
        diet_text(&r.diet_brain),
        diet_text(&r.diet_heuristic),
        prey_text(&r.diet_brain, &r.numbers_brain),
        prey_text(&r.diet_heuristic, &r.numbers_heuristic),
    ) + &fullness_text(r)
}

/// `; fullness 21:0.30, 22:own` when any arm started at a set fullness; empty otherwise
/// (today's line).
fn fullness_text(r: &CheckReport) -> String {
    if r.heuristic.iter().chain(&r.brain).all(|a| a.founded_fullness.is_none()) {
        return String::new();
    }
    let mut seeds: Vec<(u64, Option<f64>)> = r.heuristic.iter().chain(&r.brain).map(|a| (a.seed, a.founded_fullness)).collect();
    seeds.sort_by_key(|x| x.0);
    seeds.dedup_by_key(|x| x.0);
    let items: Vec<String> = seeds.iter().map(|(s, f)| f.map_or(format!("{s}:own"), |f| format!("{s}:{f:.2}"))).collect();
    format!("; fullness {}", items.join(", "))
}

/// The watchability readouts, brain/rules.
fn watch_text(b: &Holds, h: &Holds) -> String {
    format!(
        "hold median {:.1}/{:.1} s p10 {:.1}/{:.1} s; dithers/body-min {:.2}/{:.2}; parked {:.2}/{:.2}; idle {:.2}/{:.2}",
        b.hold_median_s, h.hold_median_s, b.hold_p10_s, h.hold_p10_s, b.dithers_per_body_min, h.dithers_per_body_min,
        b.parked_share, h.parked_share, b.idle_share, h.idle_share,
    )
}

/// `food k<kill share> e<eaten share>` per food, eaten share first in size.
fn diet_text(d: &[DietItem]) -> String {
    let mut d: Vec<&DietItem> = d.iter().collect();
    d.sort_by(|a, b| b.eaten_share.total_cmp(&a.eaten_share));
    d.iter().map(|x| format!("{} k{:.2} e{:.2}", x.food, x.kill_share, x.eaten_share)).collect::<Vec<_>>().join(", ")
}

/// `lineage start→end` for each animal lineage in the diet.
fn prey_text(d: &[DietItem], n: &[LineageNumbers]) -> String {
    n.iter()
        .filter(|c| d.iter().any(|x| x.food == c.lineage))
        .map(|c| format!("{} {}->{}", c.lineage, c.start, c.end))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod watch_tests {
    use super::*;

    /// PG-WATCH: the hold, dither, parked and idle counting on a hand-made sequence, with the
    /// lengths set relative to the knobs so no tuned value is pinned.
    #[test]
    fn the_watch_readouts_count_holds_dithers_parked_and_idle_seconds() {
        let watch = WatchKnobs::default();
        let hz = u64::from(cubarium_voxel_fauna::TICK_HZ);
        let ticks = |s: f64| (s * hz as f64).round() as u64;
        let (short, long) = (watch.dither_window_s / 2.0, watch.dither_window_s * 2.0);
        let menu = cubarium_voxel_fauna::menu_of(Founder::Chorister);
        let mut t = HoldTally::new(menu.named.len());
        t.start = 100;
        // Body 1: a hold running from before the arm (censored), then 1 for `short` and back
        // to 0 (one dither), then 0 for `long` and to 1 (a return, but after a long hold).
        let mut now = 100;
        t.sample(1, 0, 50, now, &watch);
        now += ticks(3.0);
        t.sample(1, 0, 50, now, &watch);
        t.sample(1, 1, now, now, &watch);
        now += ticks(short);
        t.sample(1, 0, now, now, &watch);
        now += ticks(long);
        t.sample(1, 1, now, now, &watch);
        // Body 2, born inside the arm: its first hold is measured.
        let born = 200;
        t.sample(2, 2, born, born, &watch);
        t.sample(2, 3, born, born + ticks(long * 2.0), &watch);
        assert_eq!(t.switches, 4);
        assert_eq!(t.dithers, 1, "only A -> B -> A with B under the window");
        let mut want = vec![short, long, long * 2.0];
        want.sort_by(f64::total_cmp);
        let mut got = t.lengths_s.clone();
        got.sort_by(f64::total_cmp);
        assert_eq!(got.len(), want.len(), "the censored hold is left out");
        for (g, w) in got.iter().zip(&want) {
            assert!((g - w).abs() < 1.0 / hz as f64, "{got:?} vs {want:?}");
        }
        // Seconds: asleep (not counted), awake and moving, awake and parked, awake with no
        // awake tick (parked), and idle.
        let thr = watch.parked_bl_per_s;
        t.second(1, false, true, &watch);
        for _ in 0..hz {
            t.tick_speed(1, thr * 2.0 + 0.1);
        }
        t.second(1, true, false, &watch);
        for _ in 0..hz {
            t.tick_speed(1, thr * 0.5);
        }
        t.second(1, true, true, &watch);
        t.second(2, true, false, &watch);
        t.body_seconds = 120.0;
        let h = t.finish(menu);
        assert_eq!(h.awake_body_s, 3.0);
        assert!((h.parked_share - 2.0 / 3.0).abs() < 1e-12);
        assert!((h.idle_share - 1.0 / 3.0).abs() < 1e-12);
        assert!((h.switches_per_body_min - 2.0).abs() < 1e-12, "4 switches over 2 body-minutes");
        assert!((h.dithers_per_body_min - 0.5).abs() < 1e-12);
        assert_eq!(h.holds_measured, 3);
        assert!((h.hold_median_s - want[1]).abs() < 1.0 / hz as f64);
        assert!(h.hold_p10_s >= want[0] - 1.0 / hz as f64 && h.hold_p10_s <= h.hold_median_s);
        // The idle intents are the rest class of the menu.
        assert!(h.idle_intents.iter().all(|n| is_idle_intent(n)));
        assert!(h.idle_intents.iter().any(|n| n == "rest"));
        assert!(!h.idle_intents.iter().any(|n| n == "search" || n == "feed"));
    }

    #[test]
    fn merged_arms_sum_their_watch_counts() {
        let watch = WatchKnobs::default();
        let mut a = HoldTally::new(3);
        let mut b = HoldTally::new(3);
        for t in [&mut a, &mut b] {
            t.sample(1, 0, 0, 0, &watch);
            t.sample(1, 1, 0, 10, &watch);
            t.second(1, true, true, &watch);
        }
        a.merge(b);
        assert_eq!((a.switches, a.lengths_s.len(), a.awake_s, a.idle_s), (2, 2, 2.0, 2.0));
    }

    #[test]
    fn quantiles_interpolate_and_are_nan_when_empty() {
        assert!(quantile(&[], 0.5).is_nan());
        assert_eq!(quantile(&[1.0, 3.0], 0.5), 2.0);
        assert_eq!(quantile(&[1.0, 2.0, 3.0], 0.0), 1.0);
    }
}

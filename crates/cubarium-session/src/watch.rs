//! Local observations, sampled from session publications, never by stepping a world.
//! No session parameter registry exists; all watch policy lives in `WatchConfig`.
//! Boxes use metres, include their lower bounds and exclude their upper bounds.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cubarium_observatory::Snapshot;
use cubarium_voxel::WrapM;
use cubarium_voxel_flora::Flora;
use serde::{Deserialize, Serialize};

/// Simulated seconds throughout. Defaults are interim, not ecological requirements.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WatchConfig {
    /// Simulated seconds between samples; at most one row per time bucket.
    pub sample_period_s: f64,
    /// Simulated seconds retained, including both endpoints.
    pub retention_s: f64,
    /// Simulated seconds used for stock deltas and the pre-absence baseline.
    pub comparison_s: f64,
    /// Simulated seconds without a sighting before the absence notice.
    pub absent_s: f64,
    /// Maximum completed comparison-length hours used to establish habitual presence.
    pub habitual_hours: usize,
    /// Minimum completed hours of observation before absence notices are possible.
    pub habitual_min_hours: usize,
    /// Fraction of those hours with at least one sighting required for habitual presence.
    pub habitual_fraction: f64,
    /// A stock must fall strictly below this fraction of its comparison value.
    pub stock_fraction: f64,
    /// Maximum boxes, including store hooks. New selections evict the oldest selection.
    pub max_boxes: usize,
}
impl Default for WatchConfig {
    fn default() -> Self {
        Self {
            sample_period_s: 60.0,
            retention_s: 10800.0,
            comparison_s: 3600.0,
            absent_s: 7200.0,
            habitual_hours: 3,
            habitual_min_hours: 2,
            habitual_fraction: 0.5,
            stock_fraction: 1.0 / 3.0,
            max_boxes: 64,
        }
    }
}
impl WatchConfig {
    pub fn validate(&self) -> Result<(), String> {
        if ![
            self.sample_period_s,
            self.retention_s,
            self.comparison_s,
            self.absent_s,
        ]
        .into_iter()
        .all(|v| v.is_finite() && v > 0.0)
            || self.sample_period_s > self.comparison_s
            || self.retention_s < self.comparison_s + self.absent_s
            || self.habitual_min_hours == 0
            || self.habitual_min_hours > self.habitual_hours
            || self.retention_s < self.comparison_s * self.habitual_hours as f64
            || !((self.retention_s / self.sample_period_s).ceil() < (usize::MAX - 1) as f64)
            || !self.habitual_fraction.is_finite()
            || !(0.0..1.0).contains(&self.habitual_fraction)
            || !self.stock_fraction.is_finite()
            || !(0.0..1.0).contains(&self.stock_fraction)
            || self.max_boxes == 0
        {
            return Err("invalid watch periods, fractions or box limit".into());
        }
        Ok(())
    }
    fn capacity(&self) -> usize {
        (self.retention_s / self.sample_period_s).ceil() as usize + 1
    }
}

/// Metre bounds, lower inclusive and upper exclusive. x wraps around the ring, and z too on a
/// torus (WRAP-APP). Write a seam-crossing box with x extending past `width * voxel_m`, for
/// example `[ring - 0.5, ring + 0.5)`, or with normalised `max.x < min.x`; on a torus z crosses
/// its seam the first way (`[depth_m - 0.5, depth_m + 0.5)`). A span of at least one lap covers
/// the whole axis; y and z always require min < max.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchBox {
    pub min: [f64; 3],
    pub max: [f64; 3],
}
impl PatchBox {
    pub fn validate(&self) -> Result<(), String> {
        if (0..3).all(|i| self.min[i].is_finite() && self.max[i].is_finite())
            && self.min[0] != self.max[0]
            && (1..3).all(|i| self.min[i] < self.max[i])
        {
            Ok(())
        } else {
            Err("box wants finite, distinct x bounds and min < max on y and z, in metres".into())
        }
    }
    /// Whether `p` (metres) is inside, on the world `wrap` (x always wraps; z on a torus).
    fn contains(&self, p: [f64; 3], wrap: impl Into<WrapM>) -> bool {
        let wrap = wrap.into();
        let on = |i: usize, period: f64| {
            if !(period > 0.0) {
                return p[i] >= self.min[i] && p[i] < self.max[i];
            }
            let v = p[i].rem_euclid(period);
            let min = self.min[i].rem_euclid(period);
            let max = self.max[i].rem_euclid(period);
            (self.max[i] - self.min[i]).abs() >= period
                || if min < max { v >= min && v < max } else { v >= min || v < max }
        };
        on(0, wrap.x_m) && on(2, wrap.z_m) && p[1] >= self.min[1] && p[1] < self.max[1]
    }
}

/// Stocks are organic material units, by species and pool. Missing pools mean zero.
pub type Stocks = BTreeMap<String, BTreeMap<String, f64>>;
#[derive(Clone, Debug)]
pub(crate) struct PlantSite {
    pub at: [f64; 3],
    pub species: &'static str,
    pub pools: [f64; 5],
}

/// Companion to the published observatory snapshot. It carries exact spatial stocks
/// that the observatory's whole-world population totals cannot locate.
pub(crate) fn plant_sites(flora: &Flora, voxel_m: f64) -> Vec<PlantSite> {
    let v = flora.view();
    // Attribute rooted plants to their support voxel, like AnimalRow::site.
    let at = |x, y, z| {
        [
            f64::from(x) * voxel_m,
            f64::from(y) * voxel_m,
            f64::from(z) * voxel_m,
        ]
    };
    let pools = |organic, wood, foliage, fruit, nectar| [organic, wood, foliage, fruit, nectar];
    let mut out = Vec::with_capacity(v.stands.len());
    for s in v.stands {
        out.push(PlantSite {
            at: at(s.site.x, s.site.y, s.site.z),
            species: s.species.name(),
            pools: pools(s.material(), s.wood, s.foliage, s.fruit, s.nectar),
        });
    }
    for cell in v.field.sorted() {
        for s in &cell.stocks {
            out.push(PlantSite {
                at: at(cell.site.x, cell.site.y, cell.site.z),
                species: s.species.name(),
                pools: pools(s.organic(), s.wood, s.foliage, 0.0, 0.0),
            });
        }
    }
    let vc = &v.config.latticevine;
    for f in v.cover.iter() {
        let foliage = f.leafiness * vc.leaf_mass;
        out.push(PlantSite {
            at: at(f.face.x, f.face.y, f.face.z),
            species: "latticevine",
            pools: pools(
                vc.runner_mass + foliage + f.fruit + f.nectar,
                vc.runner_mass,
                foliage,
                f.fruit,
                f.nectar,
            ),
        });
    }
    for vine in v.cover.vines() {
        out.push(PlantSite {
            at: at(vine.root.x, vine.root.y, vine.root.z),
            species: "latticevine",
            pools: pools(vine.reserve, 0.0, 0.0, 0.0, 0.0),
        });
    }
    out
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WatchRow {
    pub sim_s: f64,
    /// Display labels, not legacy code names. Counts are bodies in this sample.
    pub sightings: BTreeMap<String, usize>,
    pub stocks: Stocks,
}
impl WatchRow {
    fn sample(s: &Snapshot, plants: &[PlantSite], bounds: PatchBox) -> Self {
        let ring = s.summary.wrap_m();
        let mut row = Self {
            sim_s: s.clock.sim_elapsed_s,
            ..Self::default()
        };
        for a in &s.animals {
            if bounds.contains([a.row.x_m, a.row.y_m, a.row.z_m], ring) {
                *row.sightings.entry(a.row.label.clone()).or_default() += 1;
            }
        }
        for p in plants {
            if bounds.contains(p.at, ring) {
                for (pool, amount) in ["organic", "wood", "foliage", "fruit", "nectar"]
                    .into_iter()
                    .zip(p.pools)
                {
                    *row.stocks
                        .entry(p.species.into())
                        .or_default()
                        .entry(pool.into())
                        .or_default() += amount;
                }
            }
        }
        row
    }
}
#[derive(Default)]
struct Sighting {
    last_s: f64,
    habitual: bool,
    notified: bool,
}
struct Watch {
    key: String,
    bounds: PatchBox,
    label: String,
    persistent: bool,
    rows: VecDeque<WatchRow>,
    sightings: BTreeMap<String, Sighting>,
    low: BTreeSet<(String, String)>,
}
impl Watch {
    fn offer(&mut self, row: WatchRow, c: &WatchConfig) -> Vec<String> {
        if let Some(last) = self.rows.back() {
            // Short gaps retain observations and latches without synthesising rows.
            if row.sim_s < last.sim_s || row.sim_s - last.sim_s >= c.retention_s {
                self.rows.clear();
                self.sightings.clear();
                self.low.clear();
            } else if (row.sim_s / c.sample_period_s).floor()
                == (last.sim_s / c.sample_period_s).floor()
            {
                return Vec::new();
            }
        }
        let now = row.sim_s;
        self.rows.push_back(row);
        while self.rows.len() > c.capacity()
            || self
                .rows
                .front()
                .is_some_and(|r| now - r.sim_s > c.retention_s)
        {
            self.rows.pop_front();
        }
        let row = self.rows.back().expect("a row was pushed");
        let oldest = self.rows.front().expect("a row was pushed").sim_s;
        let hours = (((now - oldest) / c.comparison_s).floor() as usize).min(c.habitual_hours);
        // Only completed hours containing samples enter either the habitual numerator
        // or denominator (and the minimum-hours requirement). An unsampled hour is
        // neither seen nor absent evidence. Absence below likewise requires at least
        // one observed sample in each comparison-length interval of the absence window.
        let sampled_hours: Vec<_> = (0..hours)
            .filter(|h| {
                let end = now - *h as f64 * c.comparison_s;
                let start = end - c.comparison_s;
                self.rows.iter().any(|r| r.sim_s >= start && r.sim_s < end)
            })
            .collect();
        for (species, count) in &row.sightings {
            if *count == 0 {
                continue;
            }
            let present_hours = sampled_hours
                .iter()
                .copied()
                .filter(|h| {
                    let end = now - *h as f64 * c.comparison_s;
                    let start = end - c.comparison_s;
                    self.rows.iter().any(|r| {
                        r.sim_s >= start
                            && r.sim_s < end
                            && r.sightings.get(species).copied().unwrap_or(0) > 0
                    })
                })
                .count();
            let seen = self.sightings.entry(species.clone()).or_default();
            seen.last_s = now;
            seen.habitual = sampled_hours.len() >= c.habitual_min_hours
                && present_hours as f64 / sampled_hours.len() as f64 > c.habitual_fraction;
            seen.notified = false;
        }
        let mut notices = Vec::new();
        for (species, seen) in &mut self.sightings {
            if seen.habitual
                && !seen.notified
                && now - seen.last_s >= c.absent_s
                && (0..(c.absent_s / c.comparison_s).ceil() as usize).all(|h| {
                    let end = now - h as f64 * c.comparison_s;
                    let start = (end - c.comparison_s).max(now - c.absent_s);
                    // (start, end] excludes the last sighting at the absence boundary
                    // and includes the current observation, without filling gaps.
                    self.rows.iter().any(|r| r.sim_s > start && r.sim_s <= end)
                })
            {
                notices.push(format!(
                    "No {species} at {} for {:.0} minutes.",
                    self.label,
                    c.absent_s / 60.0
                ));
                seen.notified = true;
            }
        }
        // Compare only an observed row near the requested time. Gaps are never filled
        // by repeating the last row: missing evidence must not invent a collapse.
        let old = self
            .rows
            .iter()
            .rev()
            .find(|r| r.sim_s <= now - c.comparison_s)
            .filter(|r| now - c.comparison_s - r.sim_s < c.sample_period_s);
        if let Some(old) = old {
            let mut low = BTreeSet::new();
            for (species, pools) in &old.stocks {
                for (pool, before) in pools {
                    let current = amount(&row.stocks, species, pool);
                    if *before > 0.0 && current < before * c.stock_fraction {
                        let key = (species.clone(), pool.clone());
                        if !self.low.contains(&key) {
                            notices.push(format!(
                                "{species} {pool} at {} fell below {:.0}% of {:.0} minutes ago.",
                                self.label,
                                c.stock_fraction * 100.0,
                                c.comparison_s / 60.0
                            ));
                        }
                        low.insert(key);
                    }
                }
            }
            self.low = low;
        }
        notices
    }
    fn report(&self, c: &WatchConfig) -> serde_json::Value {
        let now = self.rows.back().expect("registered watches have a row");
        let old = self
            .rows
            .iter()
            .rev()
            .find(|r| r.sim_s <= now.sim_s - c.comparison_s)
            .filter(|r| now.sim_s - c.comparison_s - r.sim_s < c.sample_period_s);
        let change = old.map(|old| {
            let mut delta = now.stocks.clone();
            for (species, pools) in &old.stocks {
                for (pool, before) in pools {
                    *delta
                        .entry(species.clone())
                        .or_default()
                        .entry(pool.clone())
                        .or_default() -= before;
                }
            }
            delta
        });
        let mut eaters: BTreeMap<String, usize> = BTreeMap::new();
        for row in self
            .rows
            .iter()
            .filter(|r| r.sim_s >= now.sim_s - c.comparison_s)
        {
            for (species, n) in &row.sightings {
                if *n > 0 {
                    *eaters.entry(species.clone()).or_default() += 1;
                }
            }
        }
        serde_json::json!({"box": self.bounds, "label": self.label, "sim_s": now.sim_s,
            "stock_now": now.stocks, "change_1h": change, "comparison_sim_s": old.map(|r| r.sim_s),
            "sightings_now": now.sightings, "other_eaters_seen": eaters,
            "samples": self.rows.len(), "config": c})
    }
}
fn amount(stocks: &Stocks, species: &str, pool: &str) -> f64 {
    stocks
        .get(species)
        .and_then(|p| p.get(pool))
        .copied()
        .unwrap_or(0.0)
}

/// Bounded collection of selected patches and persistent store-surroundings hooks.
#[derive(Default)]
pub(crate) struct WatchBook {
    config: WatchConfig,
    watches: VecDeque<Watch>,
    plants: Vec<PlantSite>,
    /// Whether `plants` came with the latest publication (TICK-TAILS: a publication carries
    /// plant sites only while something watches, so the book may hold none, or old ones).
    fresh: bool,
    /// Whether any watch is registered, for the loop ([`WatchBook::wanted`]): it walks the
    /// plants for a publication only then.
    wanted: Arc<AtomicBool>,
}
impl WatchBook {
    /// The flag the loop reads before it walks the plants for a publication: set exactly while
    /// the book holds a watch.
    pub fn wanted(&self) -> Arc<AtomicBool> {
        self.wanted.clone()
    }
    fn sync_wanted(&self) {
        self.wanted.store(!self.watches.is_empty(), Ordering::SeqCst);
    }
    /// Whether the book's plant sites came with the latest publication, so a new watch can be
    /// sampled against them ([`WatchBook::patch`]); otherwise its caller fetches them
    /// ([`WatchBook::patch_with`]).
    pub fn plants_fresh(&self) -> bool {
        self.fresh
    }
    pub fn configure(&mut self, config: WatchConfig) -> Result<(), String> {
        config.validate()?;
        self.config = config;
        self.watches.clear();
        self.sync_wanted();
        Ok(())
    }
    pub fn clear(&mut self) {
        self.watches.clear();
        self.plants.clear();
        self.fresh = false;
        self.sync_wanted();
    }
    #[cfg(test)]
    pub fn publish(&mut self, snapshot: &Snapshot, plants: Vec<PlantSite>) -> Vec<String> {
        self.publish_sites(snapshot, Some(plants))
    }
    /// A publication, with the plant sites when the loop walked them (`None` when nothing was
    /// watching as it published): the watches are sampled only with them.
    pub fn publish_sites(&mut self, snapshot: &Snapshot, plants: Option<Vec<PlantSite>>) -> Vec<String> {
        let Some(plants) = plants else {
            self.plants.clear();
            self.fresh = false;
            return Vec::new();
        };
        self.plants = plants;
        self.fresh = true;
        let mut out = Vec::new();
        for w in &mut self.watches {
            if w.rows.back().is_some_and(|r| {
                (r.sim_s / self.config.sample_period_s).floor()
                    == (snapshot.clock.sim_elapsed_s / self.config.sample_period_s).floor()
            }) {
                continue;
            }
            out.extend(w.offer(
                WatchRow::sample(snapshot, &self.plants, w.bounds),
                &self.config,
            ));
        }
        out
    }
    /// Store callers supply their own surroundings box and remove it when the store goes.
    pub fn register(
        &mut self,
        key: String,
        bounds: PatchBox,
        label: String,
        persistent: bool,
        s: &Snapshot,
    ) -> Result<(), String> {
        self.register_with(key, bounds, label, persistent, s, None)
    }
    /// [`WatchBook::register`], the first row sampled against `plants` when given (sites the
    /// caller fetched with `s`), else against the book's own.
    pub fn register_with(
        &mut self,
        key: String,
        bounds: PatchBox,
        label: String,
        persistent: bool,
        s: &Snapshot,
        plants: Option<&[PlantSite]>,
    ) -> Result<(), String> {
        let out = self.register_inner(key, bounds, label, persistent, s, plants);
        self.sync_wanted();
        out
    }
    fn register_inner(
        &mut self,
        key: String,
        bounds: PatchBox,
        label: String,
        persistent: bool,
        s: &Snapshot,
        plants: Option<&[PlantSite]>,
    ) -> Result<(), String> {
        bounds.validate()?;
        if let Some(i) = self.watches.iter().position(|w| w.key == key) {
            if self.watches[i].bounds == bounds {
                return Ok(());
            }
            self.watches.remove(i);
        }
        if self.watches.len() >= self.config.max_boxes {
            let i = self
                .watches
                .iter()
                .position(|w| !w.persistent)
                .ok_or("watch box limit reached by stores")?;
            self.watches.remove(i);
        }
        let mut w = Watch {
            key,
            bounds,
            label,
            persistent,
            rows: VecDeque::new(),
            sightings: BTreeMap::new(),
            low: BTreeSet::new(),
        };
        w.offer(WatchRow::sample(s, plants.unwrap_or(&self.plants), bounds), &self.config);
        self.watches.push_back(w);
        Ok(())
    }
    pub fn remove(&mut self, key: &str) {
        self.watches.retain(|w| w.key != key);
        self.sync_wanted();
    }
    pub fn patch(
        &mut self,
        args: &serde_json::Value,
        s: &Snapshot,
    ) -> Result<serde_json::Value, String> {
        self.patch_inner(args, s, None)
    }
    /// [`WatchBook::patch`] with plant sites the caller fetched with `s` (the book's own are
    /// not fresh: [`WatchBook::plants_fresh`]).
    pub fn patch_with(
        &mut self,
        args: &serde_json::Value,
        s: &Snapshot,
        plants: &[PlantSite],
    ) -> Result<serde_json::Value, String> {
        self.patch_inner(args, s, Some(plants))
    }
    fn patch_inner(
        &mut self,
        args: &serde_json::Value,
        s: &Snapshot,
        plants: Option<&[PlantSite]>,
    ) -> Result<serde_json::Value, String> {
        let bounds: PatchBox = serde_json::from_value(
            args.get("box")
                .cloned()
                .ok_or("patch wants {box: {min: [x,y,z], max: [x,y,z]}} in metres")?,
        )
        .map_err(|e| e.to_string())?;
        let key = format!(
            "patch:{}",
            serde_json::to_string(&bounds).map_err(|e| e.to_string())?
        );
        let label = args
            .get("label")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("selected patch")
            .to_owned();
        self.register_with(key.clone(), bounds, label, false, s, plants)?;
        Ok(self
            .watches
            .iter()
            .find(|w| w.key == key)
            .expect("registered above")
            .report(&self.config))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> WatchConfig {
        // Short clocks exercise hours of mechanism without stepping any simulation.
        WatchConfig {
            sample_period_s: 1.0,
            comparison_s: 4.0,
            absent_s: 8.0,
            retention_s: 12.0,
            habitual_hours: 1,
            habitual_min_hours: 1,
            habitual_fraction: 0.5,
            stock_fraction: 1.0 / 3.0,
            max_boxes: 2,
        }
    }
    fn watch() -> Watch {
        Watch {
            key: "test".into(),
            bounds: PatchBox {
                min: [0.0; 3],
                max: [1.0; 3],
            },
            label: "grove".into(),
            persistent: false,
            rows: VecDeque::new(),
            sightings: BTreeMap::new(),
            low: BTreeSet::new(),
        }
    }
    fn row(t: usize, seen: bool, stock: f64) -> WatchRow {
        WatchRow {
            sim_s: t as f64,
            sightings: if seen {
                BTreeMap::from([("Loftstrider".into(), 1)])
            } else {
                BTreeMap::new()
            },
            stocks: BTreeMap::from([(
                "vaulttree".into(),
                BTreeMap::from([("organic".into(), stock)]),
            )]),
        }
    }
    #[test]
    fn absence_is_habitual_once_and_rearms_after_return() {
        let c = config();
        let mut w = watch();
        for t in 0..=4 {
            assert!(w.offer(row(t, true, 1.0), &c).is_empty());
        }
        for t in 5..12 {
            assert!(w.offer(row(t, false, 1.0), &c).is_empty());
        }
        assert_eq!(w.offer(row(12, false, 1.0), &c).len(), 1);
        for t in 13..=20 {
            assert!(w.offer(row(t, false, 1.0), &c).is_empty());
        }
        for t in 21..=25 {
            assert!(w.offer(row(t, true, 1.0), &c).is_empty());
        }
        for t in 26..33 {
            assert!(w.offer(row(t, false, 1.0), &c).is_empty());
        }
        assert_eq!(w.offer(row(33, false, 1.0), &c).len(), 1);
    }
    #[test]
    fn rare_sightings_and_gaps_do_not_imply_absence() {
        let c = config();
        let mut w = watch();
        for t in 0..=20 {
            assert!(w.offer(row(t, t == 4, 1.0), &c).is_empty());
        }
        let mut w = watch();
        for t in 0..=4 {
            w.offer(row(t, true, 1.0), &c);
        }
        assert!(w.offer(row(6, false, 1.0), &c).is_empty());
        assert_eq!(w.rows.len(), 6, "short gaps keep only the observed samples");
        assert!(w.offer(row(18, false, 1.0), &c).is_empty());
        assert_eq!(w.rows.len(), 1);
    }
    #[test]
    fn habitual_means_seen_in_most_completed_hours() {
        let mut c = config();
        c.habitual_hours = 3;
        c.habitual_min_hours = 2;
        let mut usual = watch();
        let mut rare = watch();
        for t in 0..=12 {
            usual.offer(row(t, t % 4 == 0, 1.0), &c);
            rare.offer(row(t, t == 0 || t == 12, 1.0), &c);
        }
        for t in 13..20 {
            assert!(usual.offer(row(t, false, 1.0), &c).is_empty());
            assert!(rare.offer(row(t, false, 1.0), &c).is_empty());
        }
        assert_eq!(usual.offer(row(20, false, 1.0), &c).len(), 1);
        assert!(rare.offer(row(20, false, 1.0), &c).is_empty());
    }
    #[test]
    fn unsampled_hours_are_neither_habitual_nor_absence_evidence() {
        let mut c = config();
        c.habitual_hours = 3;
        c.habitual_min_hours = 2;
        let mut w = watch();
        w.offer(row(0, true, 1.0), &c);
        w.offer(row(8, true, 1.0), &c);
        assert!(
            !w.sightings["Loftstrider"].habitual,
            "only one sampled hour"
        );
        w.offer(row(12, true, 1.0), &c);
        assert!(
            w.sightings["Loftstrider"].habitual,
            "seen in both sampled hours"
        );
        assert!(
            w.offer(row(20, false, 1.0), &c).is_empty(),
            "an hour was unsampled"
        );
        assert_eq!(w.offer(row(24, false, 1.0), &c).len(), 1);
    }
    #[test]
    fn short_gaps_keep_stock_latches_and_require_an_observed_comparison() {
        let c = config();
        let mut w = watch();
        for t in 0..=4 {
            w.offer(row(t, false, 12.0), &c);
        }
        assert_eq!(w.offer(row(5, false, 1.0), &c).len(), 1);
        assert!(
            w.offer(row(7, false, 1.0), &c).is_empty(),
            "low latch survives the gap"
        );
        assert!(
            w.offer(row(10, false, 0.1), &c).is_empty(),
            "no sample at comparison time"
        );
        assert!(w.report(&c)["change_1h"].is_null());
        assert!(
            w.offer(row(11, false, 0.1), &c).is_empty(),
            "missing comparison kept the latch"
        );
    }
    #[test]
    fn stock_threshold_latches_clears_and_recurs() {
        let c = config();
        let mut w = watch();
        for t in 0..4 {
            w.offer(row(t, false, 12.0), &c);
        }
        assert!(
            w.offer(row(4, false, 6.0), &c).is_empty(),
            "half is not a collapse"
        );
        assert!(
            w.offer(row(5, false, 4.0), &c).is_empty(),
            "exactly one third is not below it"
        );
        assert_eq!(w.offer(row(6, false, 1.0), &c).len(), 1);
        assert!(w.offer(row(7, false, 1.0), &c).is_empty());
        assert!(
            w.offer(row(8, false, 12.0), &c).is_empty(),
            "recovery clears the latch"
        );
        for t in 9..=12 {
            assert!(w.offer(row(t, false, 12.0), &c).is_empty());
        }
        assert_eq!(w.offer(row(13, false, 1.0), &c).len(), 1);
    }
    #[test]
    fn missing_species_is_zero_stock_and_delta() {
        let c = config();
        let mut w = watch();
        for t in 0..4 {
            w.offer(row(t, false, 12.0), &c);
        }
        let mut empty = row(4, false, 0.0);
        empty.stocks.clear();
        assert_eq!(w.offer(empty, &c).len(), 1);
        assert_eq!(w.report(&c)["change_1h"]["vaulttree"]["organic"], -12.0);
    }
    #[test]
    fn ring_is_bounded_and_query_matches_rows() {
        let c = config();
        let mut w = watch();
        for t in 0..100 {
            w.offer(row(t, t % 2 == 0, t as f64), &c);
        }
        assert_eq!(w.rows.len(), c.capacity());
        assert_eq!(w.rows.front().unwrap().sim_s, 99.0 - c.retention_s);
        let q = w.report(&c);
        assert_eq!(q["stock_now"]["vaulttree"]["organic"], 99.0);
        assert_eq!(q["change_1h"]["vaulttree"]["organic"], c.comparison_s);
        assert_eq!(q["other_eaters_seen"]["Loftstrider"], 2);
        assert_eq!(q["comparison_sim_s"], 95.0);
        assert_eq!(q["samples"], c.capacity());
        let mut w = watch();
        w.offer(row(0, true, 1.0), &c);
        assert!(w.report(&c)["change_1h"].is_null());
        assert!(w.offer(row(0, true, 20.0), &c).is_empty());
        assert_eq!(w.rows.len(), 1, "one row per time bucket");
    }
    #[test]
    fn config_and_boxes_validate_and_serde_defaults() {
        assert!(config().validate().is_ok());
        let mut c = config();
        c.retention_s = c.comparison_s;
        assert!(c.validate().is_err());
        let decoded: WatchConfig = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(decoded.validate().is_ok());
        let invalid = PatchBox {
            min: [0.0; 3],
            max: [0.0; 3],
        };
        assert!(invalid.validate().is_err());
        assert!(watch().bounds.contains([0.0; 3], 8.0));
        assert!(!watch().bounds.contains([1.0; 3], 8.0));
    }
    #[test]
    fn seam_bounds_wrap_only_x_and_keep_half_open_edges() {
        for (min, max) in [(7.5, 8.5), (7.5, 0.5), (-0.5, 0.5)] {
            let bounds = PatchBox {
                min: [min, 0.0, 0.0],
                max: [max, 1.0, 1.0],
            };
            assert!(bounds.validate().is_ok());
            for x in [7.5, 0.0, 0.25, 8.25] {
                assert!(bounds.contains([x, 0.5, 0.5], 8.0));
            }
            for p in [
                [0.5, 0.5, 0.5],
                [7.0, 0.5, 0.5],
                [0.0, 1.0, 0.5],
                [0.0, 0.5, 1.0],
            ] {
                assert!(!bounds.contains(p, 8.0));
            }
        }
        let whole_ring = PatchBox {
            min: [1.0, 0.0, 0.0],
            max: [9.0, 1.0, 1.0],
        };
        assert!(whole_ring.contains([1.0, 0.5, 0.5], 8.0));
        assert!(whole_ring.contains([0.0, 0.5, 0.5], 8.0));
    }
}

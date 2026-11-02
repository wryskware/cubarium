//! **The coexistence check**: the closed loop ([`crate::web::Web`]) started from a sim save,
//! run a few game days, and read for what the goal and the dynamic yardsticks need — each
//! lineage's count at the start and end, its adults' mean fullness over the last day, and
//! the consumers' share of plant production.
//!
//! The plant half is built once from the save (it reads only `flora.*`, which the solver
//! does not move: [`super::problem::Problem`] refuses a gene on `flora.*` when this check is
//! on) and cloned for every evaluation; the animal half is built afresh on each candidate's
//! parameters from the save's own bodies and clutches.

use std::path::Path;

use cubarium_voxel_fauna::{Food, Founder};
use cubarium_voxel_flora::Species;
use cubarium_voxel_sim::params::Params;

use crate::flora::model::Model;
use crate::web::{start, start::FaunaCensus, Web};

/// The patch the animal half's responses were fitted on (`examples/web_model.rs`
/// `PATCH_FACES`, `PATCH_REF_AREA`; the same numbers `examples/wmsync.rs` uses).
const PATCH_FACES: f64 = 4748.0;
const PATCH_REF_AREA: [f64; Food::COUNT] = [74.19, 30.66, 74.19, 32.69, 15.09, 0.0, 0.0, 0.0];

/// A save made ready to run: its plant half and its animals.
#[derive(Clone)]
pub struct WebStart {
    pub flora: Model,
    pub census: FaunaCensus,
    pub minute0: f64,
}

/// What one run shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebOutcome {
    /// Bodies per lineage at the start and at the end.
    pub n0: [f64; Founder::COUNT],
    pub n1: [f64; Founder::COUNT],
    /// The lowest count over the run (sampled once a game hour).
    pub n_min: [f64; Founder::COUNT],
    /// Adults' mean fullness (reserve over its cap), averaged over the last game day's
    /// hourly samples; `NaN` with no adult.
    pub adult_fullness: [f64; Founder::COUNT],
    /// Over the run: leaf the plants built, leaf the animals took (photosynthetic foliage,
    /// not the glowcap's caps), everything living the animals took (foliage, caps, nectar,
    /// fruit, film), and all fixation.
    pub leaf_built: f64,
    pub leaf_taken: f64,
    pub living_taken: f64,
    pub fixed: f64,
    pub days: f64,
}

impl WebOutcome {
    /// `leaf_taken / leaf_built`.
    pub fn leaf_share(&self) -> f64 {
        self.leaf_taken / self.leaf_built
    }

    /// `living_taken / fixed`.
    pub fn consumed_share(&self) -> f64 {
        self.living_taken / self.fixed
    }

    /// End over start, for a lineage present at the start.
    pub fn pop_ratio(&self, f: Founder) -> Option<f64> {
        let k = f.index();
        (self.n0[k] > 0.0).then(|| self.n1[k] / self.n0[k])
    }
}

/// **Read a save** (`world.bin`, `flora.bin`, `fauna.bin`) into a [`WebStart`]: the plant
/// half on `p` (`start::flora`, weather replayed from `wseed`) and every founded body and
/// clutch of the fauna save, as `examples/wmsync.rs` reads them.
pub fn read_start(p: &Params, save: &Path, wseed: u64) -> Result<WebStart, String> {
    let flora = start::flora(p, save, &[], wseed)?;
    let s = cubarium_voxel_sim::saved::load(save, &[])?;
    let fv = s.fauna.view();
    let mut census = FaunaCensus { tick: fv.tick, ..FaunaCensus::default() };
    for a in fv.animals {
        if let Some(f) = a.founder {
            let host = a.attached.and_then(|r| fv.animal(r.host)).and_then(|h| h.founder);
            census.bodies.push((f, a.body, a.reserve, a.age_ticks, host));
        }
    }
    for c in fv.clutches {
        census.clutches.push((c.lineage, c.count, c.organic, c.laid_tick, c.dormancy.is_some()));
    }
    let minute0 = flora.minute();
    Ok(WebStart { flora, census, minute0 })
}

fn faces(m: &Model) -> f64 {
    m.zones.zones.iter().map(|z| z.area).sum()
}

/// **Run the loop** on `p` from `s` for `days` game days (mean field).
pub fn run(p: &Params, s: &WebStart, days: f64) -> WebOutcome {
    let mut fauna = start::fauna(p, start::closed_fits(), &s.census, &Founder::ALL, 1.0);
    fauna.area_scale = faces(&s.flora) / PATCH_FACES;
    fauna.ref_area = PATCH_REF_AREA;
    let mut w = Web::new(s.flora.clone(), fauna);
    let mut o = WebOutcome { days, ..WebOutcome::default() };
    for f in Founder::ALL {
        o.n0[f.index()] = w.fauna.census(f).n;
    }
    o.n_min = o.n0;
    let a = w.snap();
    let m0 = w.minute();
    let day_min = w.day_s() / 60.0;
    let end = m0 + days * day_min;
    let hours = (days * day_min / 60.0).ceil().max(1.0) as usize;
    let mut full = [(0.0, 0.0); Founder::COUNT];
    for h in 1..=hours {
        let to = (m0 + h as f64 * 60.0).min(end);
        w.run_to(to);
        let last_day = to > end - day_min - 1e-9;
        for f in Founder::ALL {
            let k = f.index();
            let c = w.fauna.census(f);
            o.n_min[k] = o.n_min[k].min(c.n);
            if last_day {
                if let Some(x) = adult_fullness(&w, f) {
                    full[k].0 += x;
                    full[k].1 += 1.0;
                }
            }
        }
    }
    let b = w.snap();
    for f in Founder::ALL {
        let k = f.index();
        o.n1[k] = b.census[k].n;
        o.adult_fullness[k] = if full[k].1 > 0.0 { full[k].0 / full[k].1 } else { f64::NAN };
    }
    let built = |s: &crate::web::Snap| s.flora.prod_z.iter().map(|z| z[3]).sum::<f64>();
    o.leaf_built = built(&b) - built(&a);
    let (ta, tb) = (&a.flora.taken, &b.flora.taken);
    let glow = Species::Glowcap.index();
    let leaf = |t: &crate::Take| t.foliage.iter().enumerate().filter(|(i, _)| *i != glow).map(|(_, v)| v).sum::<f64>();
    o.leaf_taken = leaf(tb) - leaf(ta);
    let living = |t: &crate::Take| t.foliage.iter().sum::<f64>() + t.nectar + t.fruit + t.film;
    o.living_taken = living(tb) - living(ta);
    o.fixed = b.flora.fixed - a.flora.fixed;
    o
}

/// Adults' mean fullness now (free bodies at or over `birth_body`), `None` with none.
fn adult_fullness(w: &Web, f: Founder) -> Option<f64> {
    let sc = w.fauna.phys(f).core;
    let (mut n, mut s) = (0.0, 0.0);
    for c in &w.fauna.pops[f.index()] {
        if c.host.is_none() && c.b.body >= sc.birth_body && c.n > 0.0 {
            n += c.n;
            s += c.n * c.b.reserve / sc.reserve_of(c.b.body).max(1e-300);
        }
    }
    (n > 0.0).then(|| s / n)
}

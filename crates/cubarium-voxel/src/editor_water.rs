//! **The map editor's water** (map editor 2 contract §1, `design/handoffs/map-editor-2-contract-2026-10-24.md`):
//! a dry copy of a world to rebuild water on ([`World::drained`]), the one spring set live
//! ([`World::set_spring`], [`World::spring_report`]), the books ([`World::books`]) and the
//! read-only declaration checks ([`World::declaration_problems`],
//! [`World::check_raised_lake`]). Nothing here is a water rule: the phases in
//! [`crate::water`] still decide how water moves.
use serde::{Deserialize, Serialize};

use crate::{Command, World, raised::RaisedLake};

/// What feeds the spring's stream ([`SpringSpec::supply`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpringSupply {
    /// The aquifer above [`crate::Config::reentry_floor_head_m`].
    Aquifer,
    /// The lumped atmosphere above [`World::stream_floor_m3`] (closed budget only).
    Atmosphere,
    /// The Core's reservoir (a map whose `core` section is enabled).
    Core,
}

impl SpringSupply {
    pub fn name(self) -> &'static str {
        match self {
            SpringSupply::Aquifer => "aquifer",
            SpringSupply::Atmosphere => "atmosphere",
            SpringSupply::Core => "core",
        }
    }

    pub fn parse(s: &str) -> Option<SpringSupply> {
        match s {
            "aquifer" => Some(SpringSupply::Aquifer),
            "atmosphere" => Some(SpringSupply::Atmosphere),
            "core" => Some(SpringSupply::Core),
            _ => None,
        }
    }
}

/// The one spring a map has: where, its stream's base rate, and what feeds it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringSpec {
    pub at: (u32, u32, u32),
    pub rate_m3_s: f64,
    pub supply: SpringSupply,
}

/// The spring as it stands ([`World::spring_report`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringReport {
    pub at: (u32, u32, u32),
    /// The stream's base rate ([`crate::Config::reentry_m3_per_s`]).
    pub rate_m3_s: f64,
    pub supply: SpringSupply,
    /// The supply's store less its floor: the aquifer above `reentry_floor_head_m`, the
    /// atmosphere above [`World::stream_floor_m3`], or the Core's reservoir.
    pub supply_left_m3: f64,
    /// [`crate::Config::reentry_floor_head_m`].
    pub floor_head_m: f64,
    /// The head-driven seep at the spring cell now, m³/s (`spring_k_m2_per_s` × the head
    /// over the cell; no rate to set).
    pub seep_m3_s: f64,
    /// The stream the last tick delivered, m³/s.
    pub stream_m3_s: f64,
}

/// **The books**: every store, and the ledger's account of them ([`World::books`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Books {
    pub total_m3: f64,
    pub free_m3: f64,
    pub pore_m3: f64,
    pub aquifer_m3: f64,
    pub reservoir_m3: f64,
    pub atmosphere_m3: f64,
    pub cloud_m3: f64,
    /// What the ledger's fluxes say the stores hold ([`crate::Ledger::expected_total`]).
    pub expected_m3: f64,
    /// `total − expected`: every flux counted, so anything here is a leak.
    pub residual_m3: f64,
    /// [`crate::Ledger::displaced_out`]: water a terrain edit left nowhere to go.
    pub displaced_out_m3: f64,
}

/// A declaration the terrain refuses ([`World::declaration_problems`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeclarationProblem {
    /// `outlet`, `spring`, `lake_drain`, `lake_datum` or `raised_lake`.
    pub name: String,
    pub cell: Option<[u32; 3]>,
    pub why: String,
}

impl World {
    /// **The free water in these columns, removed** (map editor checkpoint 3, a brush's fade
    /// fallback): every wet void cell of each column `(x, z)` emptied, each as a
    /// [`Command::RemoveWater`] (booked `user_in −=`, the drain's convention), so the books
    /// close. Pore water stays. Columns off the world are skipped. The volume taken, m³.
    pub fn fade_water(&mut self, columns: &[(u32, u32)]) -> f64 {
        let (wrap, height) = (self.config.wrap(), self.config.height);
        let cell = self.config.voxel_volume();
        let mut taken = 0.0;
        for &(x, z) in columns {
            // Only canonical columns of this world.
            if wrap.col(i64::from(x), i64::from(z)) != Some((x, z)) {
                continue;
            }
            for y in 0..height {
                let i = self.config.index(i64::from(x), y, z);
                if self.material[i].is_solid() || !(self.free[i] > 0.0) {
                    continue;
                }
                taken -= self.apply(Command::RemoveWater { x: i64::from(x), y, z, volume_m3: 2.0 * cell });
            }
        }
        taken
    }

    /// **A dry copy**: the same config, material and declarations (outlet cell,
    /// `outlet_open`, spring cell, lake drain, lake datum, raised lakes), with every water
    /// store zero, the ledger the default and the tick 0. What Rebuild prepares water on,
    /// so W never runs twice on one world ([`World::charge_and_hydrate`] accepts it).
    pub fn drained(&self) -> World {
        let mut w = World::allocate_terrain(self.config.clone(), Vec::new());
        w.material = self.material.clone();
        w.terrain_version = self.terrain_version;
        w.soil = crate::soil::Soil::build(&w.config, &w.material);
        w.outlet_cell = self.outlet_cell;
        w.outlet_open = self.outlet_open;
        w.spring_cell = self.spring_cell;
        w.lake_drain = self.lake_drain.clone();
        w.lake_datum_y = self.lake_datum_y;
        w.weather = crate::weather::Weather::fresh(&w.config, 0, None);
        w.rebuild_active_sets();
        w
    }

    /// **Set the one spring, live**: its cell, the stream's base rate
    /// ([`crate::Config::reentry_m3_per_s`]) and its supply
    /// ([`crate::Config::reentry_from_aquifer`], and `core.enabled`: the Core acts only on an
    /// aquifer-fed stream, so `Core` turns it on and `Aquifer` off). `None` removes the
    /// spring cell and leaves the rate. Refused by name, with nothing changed, for a cell
    /// outside the world or in solid ground, a non-finite or negative rate, and
    /// `Atmosphere` on an open budget.
    pub fn set_spring(&mut self, spec: Option<SpringSpec>) -> anyhow::Result<()> {
        let Some(spec) = spec else {
            self.spring_cell = None;
            return Ok(());
        };
        let c = &self.config;
        let (x, y, z) = spec.at;
        anyhow::ensure!(
            x < c.width && y < c.height && z < c.depth,
            "spring cell ({x}, {y}, {z}) is outside the world"
        );
        anyhow::ensure!(
            !self.material[c.index(i64::from(x), y, z)].is_solid(),
            "spring cell ({x}, {y}, {z}) is solid ground"
        );
        anyhow::ensure!(
            spec.rate_m3_s.is_finite() && spec.rate_m3_s >= 0.0,
            "spring rate {} m³/s is not a finite, non-negative rate",
            spec.rate_m3_s
        );
        // Every resolved config carries a `core` section (on by default), and the Core
        // acts only on an aquifer-fed stream, so the supply is its switch: `core` turns it
        // on and `aquifer` off.
        let (from_aquifer, core) = match spec.supply {
            SpringSupply::Atmosphere => {
                anyhow::ensure!(
                    c.closed_water_budget,
                    "supply atmosphere needs a closed water budget"
                );
                (false, c.core.enabled)
            }
            SpringSupply::Core => (true, true),
            SpringSupply::Aquifer => (true, false),
        };
        self.spring_cell = Some(spec.at);
        self.config.reentry_m3_per_s = spec.rate_m3_s;
        self.config.reentry_from_aquifer = from_aquifer;
        self.config.core.enabled = core;
        Ok(())
    }

    /// What feeds the spring now, as [`World::set_spring`] reads it.
    pub fn spring_supply(&self) -> SpringSupply {
        if !self.config.reentry_from_aquifer {
            SpringSupply::Atmosphere
        } else if self.config.core.enabled {
            SpringSupply::Core
        } else {
            SpringSupply::Aquifer
        }
    }

    /// The spring as it stands, or `None` with no spring cell. Read-only.
    pub fn spring_report(&self) -> Option<SpringReport> {
        let (x, y, z) = self.spring_cell?;
        let c = &self.config;
        let supply = self.spring_supply();
        let supply_left_m3 = match supply {
            SpringSupply::Aquifer => {
                self.aquifer_m3 - c.aquifer_volume_for_head(c.reentry_floor_head_m)
            }
            SpringSupply::Atmosphere if c.closed_water_budget => {
                self.atmosphere_m3 - self.stream_floor_m3()
            }
            SpringSupply::Atmosphere => 0.0,
            SpringSupply::Core => self.reservoir_m3,
        }
        .max(0.0);
        let seep_m3_s = if self.aquifer_m3 > 0.0 && c.spring_k_m2_per_s > 0.0 {
            c.spring_k_m2_per_s * (c.aquifer_head_m(self.aquifer_m3) - f64::from(y) * c.voxel_m).max(0.0)
        } else {
            0.0
        };
        Some(SpringReport {
            at: (x, y, z),
            rate_m3_s: c.reentry_m3_per_s,
            supply,
            supply_left_m3,
            floor_head_m: c.reentry_floor_head_m,
            seep_m3_s,
            stream_m3_s: self.weather.stream_m3_s,
        })
    }

    /// **The books**: every store and the ledger's account of them. Read-only: the free
    /// water is summed over the wet set when it is current (a pass over the grid otherwise),
    /// so it costs the water there is, not the world's size.
    pub fn books(&self) -> Books {
        let n = self.free.len();
        let fraction: f64 = if self.wet.needs_rebuild(n) {
            self.free
                .iter()
                .zip(self.material.iter())
                .filter(|(_, m)| !m.is_solid())
                .map(|(f, _)| *f)
                .sum()
        } else {
            self.wet.members().into_iter().map(|i| self.free[i]).sum()
        };
        let free_m3 = fraction * self.config.voxel_volume();
        let pore_m3 = self.pore_m3();
        let total_m3 = self.aquifer_m3
            + self.reservoir_m3
            + free_m3
            + pore_m3
            + self.atmosphere_m3
            + self.cloud_m3;
        let expected_m3 = self.ledger.expected_total();
        Books {
            total_m3,
            free_m3,
            pore_m3,
            aquifer_m3: self.aquifer_m3,
            reservoir_m3: self.reservoir_m3,
            atmosphere_m3: self.atmosphere_m3,
            cloud_m3: self.cloud_m3,
            expected_m3,
            residual_m3: total_m3 - expected_m3,
            displaced_out_m3: self.ledger.displaced_out,
        }
    }

    /// Whether `lake` stands on this terrain, and where ([`crate::raised::Extent`]); the
    /// reason by name when it does not. Read-only.
    pub fn check_raised_lake(&self, lake: &RaisedLake) -> anyhow::Result<crate::raised::Extent> {
        crate::raised::checked_extent(self, lake)
    }

    /// Every declaration this terrain refuses: an outlet, spring or lake-drain cell outside
    /// the world or in solid ground, a lake datum above the world, a raised lake with no
    /// bowl. Read-only; empty when every declaration stands.
    pub fn declaration_problems(&self) -> Vec<DeclarationProblem> {
        let c = &self.config;
        let mut out = Vec::new();
        let cells = [("outlet", self.outlet_cell), ("spring", self.spring_cell)]
            .into_iter()
            .filter_map(|(n, cell)| cell.map(|cell| (n, cell)))
            .chain(self.lake_drain.iter().map(|&cell| ("lake_drain", cell)));
        for (name, (x, y, z)) in cells {
            let why = if x >= c.width || y >= c.height || z >= c.depth {
                Some("outside the world".to_string())
            } else if self.material[c.index(i64::from(x), y, z)].is_solid() {
                Some("in solid ground".to_string())
            } else {
                None
            };
            if let Some(why) = why {
                out.push(DeclarationProblem { name: name.into(), cell: Some([x, y, z]), why });
            }
        }
        if let Some(y) = self.lake_datum_y
            && y >= c.height
        {
            out.push(DeclarationProblem {
                name: "lake_datum".into(),
                cell: None,
                why: format!("row {y} is above the world's height {}", c.height),
            });
        }
        for lake in &c.raised_lakes {
            if let Err(e) = self.check_raised_lake(lake) {
                out.push(DeclarationProblem {
                    name: "raised_lake".into(),
                    cell: Some(lake.at),
                    why: format!("{e:#}"),
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Config};

    fn world() -> World {
        let mut w = World::empty(Config {
            width: 6,
            height: 6,
            depth: 3,
            voxel_m: 0.2,
            initial_aquifer_head_m: 0.3,
            ..Config::default()
        });
        w.outlet_cell = Some((1, 1, 1));
        w.spring_cell = Some((4, 2, 0));
        w
    }

    #[test]
    fn remove_water_is_capped_signed_and_booked_and_a_bad_volume_books_nothing() {
        let mut w = world();
        let cell = w.config().voxel_volume();
        let put = w.apply(Command::AddWater { x: 2, y: 3, z: 1, volume_m3: 0.4 * cell });
        let user = w.ledger.user_in;
        // x wraps: -4 is 2 on a six-wide world.
        let took = w.apply(Command::RemoveWater { x: -4, y: 3, z: 1, volume_m3: 9.0 * cell });
        assert!((took + put).abs() < 1e-15, "capped by the cell's water, returned negative");
        assert!((w.ledger.user_in - (user - put)).abs() < 1e-15);
        assert_eq!(w.view().free[w.config().index(2, 3, 1)], 0.0);
        assert!(w.view().total_residual().abs() < 1e-12);
        let ledger = w.ledger.clone();
        for bad in [
            Command::RemoveWater { x: 2, y: 3, z: 1, volume_m3: f64::NAN },
            Command::RemoveWater { x: 2, y: 3, z: 1, volume_m3: -1.0 },
            Command::RemoveWater { x: 2, y: 6, z: 1, volume_m3: 1.0 },
            Command::RemoveWater { x: 2, y: 3, z: 3, volume_m3: 1.0 },
        ] {
            assert_eq!(w.apply(bad), 0.0);
        }
        assert_eq!(w.ledger, ledger, "refusals book nothing");
    }

    #[test]
    fn drained_keeps_terrain_and_declarations_with_every_store_empty() {
        let mut w = world();
        w.apply(Command::AddWater { x: 1, y: 2, z: 2, volume_m3: 0.001 });
        w.step_with(1);
        let mut d = w.drained();
        assert_eq!(d.books(), Books::default());
        assert_eq!(d.view().total_water_m3(), 0.0);
        assert_eq!((d.tick(), &d.ledger), (0, &crate::Ledger::default()));
        assert_eq!(d.terrain_hash(), w.terrain_hash());
        assert_eq!((d.outlet_cell, d.spring_cell, d.outlet_open), (w.outlet_cell, w.spring_cell, w.outlet_open));
        d.charge_and_hydrate().expect("a drained world is dry terrain");
    }

    #[test]
    fn set_spring_refuses_by_name_and_reports_its_supply() {
        let mut w = world();
        let ok = SpringSpec { at: (3, 2, 1), rate_m3_s: 0.01, supply: SpringSupply::Aquifer };
        for (spec, why) in [
            (SpringSpec { at: (3, 0, 1), ..ok }, "solid"),
            (SpringSpec { at: (3, 9, 1), ..ok }, "outside"),
            (SpringSpec { rate_m3_s: -1.0, ..ok }, "rate"),
            (SpringSpec { supply: SpringSupply::Atmosphere, ..ok }, "closed water budget"),
        ] {
            let err = match w.set_spring(Some(spec)) {
                Ok(()) => panic!("{spec:?} was accepted"),
                Err(e) => format!("{e:#}"),
            };
            assert!(err.contains(why), "{err}");
        }
        assert_eq!(w.spring_cell, Some((4, 2, 0)), "a refusal changes nothing");
        w.set_spring(Some(ok)).unwrap();
        let r = w.spring_report().unwrap();
        assert_eq!((r.at, r.rate_m3_s, r.supply), ((3, 2, 1), 0.01, SpringSupply::Aquifer));
        let c = w.config();
        let left = w.aquifer_m3 - c.aquifer_volume_for_head(c.reentry_floor_head_m);
        assert!((r.supply_left_m3 - left.max(0.0)).abs() < 1e-15);
        w.set_spring(Some(SpringSpec { supply: SpringSupply::Core, ..ok })).unwrap();
        assert_eq!(w.spring_report().unwrap().supply, SpringSupply::Core);
        assert_eq!(w.spring_report().unwrap().supply_left_m3, w.reservoir_m3);
        w.set_spring(None).unwrap();
        assert!(w.spring_report().is_none());
    }

    #[test]
    fn declaration_problems_name_solid_and_outside_cells() {
        let mut w = world();
        assert!(w.declaration_problems().is_empty());
        w.outlet_cell = Some((1, 0, 1));
        w.lake_drain = vec![(9, 1, 1)];
        let p = w.declaration_problems();
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p.iter().any(|p| p.name == "outlet" && p.why.contains("solid")));
        assert!(p.iter().any(|p| p.name == "lake_drain" && p.why.contains("outside")));
    }
}

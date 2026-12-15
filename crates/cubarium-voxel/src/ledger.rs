use serde::{Deserialize, Serialize};

/// Cumulative external water fluxes since the world began, in cubic metres. Every
/// change in total stored water is explained by these; internal transfers (falling,
/// spreading, infiltration, drainage, springs) never appear here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ledger {
    pub rain_in: f64,
    /// Water the user's commands put in, **signed**: an `AddWater` or a positive
    /// `ChargeAquifer` adds, a `ChargeAquifer` withdrawal or a `RemoveWater` subtracts.
    /// Refused amounts are never booked here.
    pub user_in: f64,
    /// Water lifted off open free-water surfaces. In the **open** budget it leaves the
    /// world; in the closed one it is the flow *into* [`crate::World::atmosphere_m3`]
    /// and is counted again in `atmosphere_in`. Either way it left the in-world stores,
    /// so [`Ledger::expected_stored`] subtracts it in both.
    pub evaporation_out: f64,
    /// Free water the named outlet exported. Out of the world in the open budget; into
    /// the atmosphere store in the closed one (the return loop: the river that leaves
    /// the strip comes back as weather, not as a second reservoir).
    pub outlet_out: f64,
    /// Pore water taken out of the soil by plants, cubic metres. The one loss term for
    /// [`crate::Command::WithdrawPore`]. Under the open budget transpired water leaves
    /// the world; under the closed one it is the flow into the atmosphere store, like
    /// evaporation.
    pub transpiration_out: f64,
    /// Water removed because a terrain edit left it nowhere to go. Should stay zero;
    /// reported rather than hidden.
    pub displaced_out: f64,
    /// Total stored water at creation, so `residual` can be computed from a snapshot.
    pub initial_stored: f64,
    /// Cumulative water deposited **into** the lumped atmosphere store: evaporation,
    /// transpiration and the outlet's export under a closed budget, plus whatever the
    /// user's lever added. Stays zero under the open budget, where those flows simply
    /// leave the world.
    pub atmosphere_in: f64,
    /// Cumulative water the rain drew back **out** of the atmosphere store and the
    /// sky cells accepted. Rain refused by a full world is refunded here, so this is
    /// what actually fell.
    pub atmosphere_out: f64,
    /// The share of `atmosphere_in` the user's lever put there — `user_in`'s counterpart
    /// for the store. Reporting only; the conservation arithmetic uses `atmosphere_in`.
    pub user_atmosphere_in: f64,
    /// Atmosphere store at creation, so the atmosphere residual can be computed from a
    /// snapshot exactly as `initial_stored` does it for the in-world stores.
    pub initial_atmosphere: f64,
    /// Rain events of every mode **started** since the world began
    /// (`crate::weather::WeatherCounts` has them per mode). A count, not a flux.
    pub rain_events: u64,
    /// Water the closed cycle returned as a **stream at the spring cell**, cubic metres.
    ///
    /// The second return path of route B (`design/handoffs/voxel-water-cycle-2026-09-20.md`
    /// plus Wrysk's decision of 2026-09-21): the river that leaves the bottom lake at the
    /// outlet re-enters at the top of the ring instead of only falling back as showers.
    /// It comes **out of** [`crate::World::atmosphere_m3`] — counted again in
    /// `atmosphere_out` — and **into** the in-world stores, so it is an inflow here
    /// exactly as `rain_in` is. Zero under the open budget, which has no store to draw on.
    pub reentry_in: f64,
    /// **The cloud stage** (CORE-SEASON): vapour aloft that condensed into
    /// [`crate::World::cloud_m3`], cubic metres. Internal to the sky (both halves sit in
    /// [`Ledger::expected_atmosphere`]); booked so the cloud store has its own identity,
    /// [`Ledger::expected_cloud`].
    pub condensed: f64,
    /// Cloud water that evaporated back into vapour as the air warmed (burn-off).
    pub cloud_evaporated: f64,
    /// Of `atmosphere_out`, what fell out of the cloud store (its own rain-out and the
    /// convective events' draw on it).
    pub cloud_rain: f64,
    /// **The Core** (CORE-SEASON): groundwater that seeped from the aquifer into the Core's
    /// reservoir ([`crate::World::reservoir_m3`]), cubic metres, the founding charge
    /// included, net of what the Core returned to the aquifer (the drawdown's return,
    /// [`crate::Core::drawdown`]). Internal to the in-world stores; booked so the reservoir
    /// has its own identity, [`Ledger::expected_reservoir`].
    pub core_seep: f64,
    /// What the Core's pump lifted out of its reservoir to the spring.
    pub core_pumped: f64,
    /// **The dry season's soil evaporation** (ECO-REBALANCE DRY-SOIL, [`crate::water::dry_soil`]):
    /// of [`Ledger::evaporation_out`], the pore water the dry season's sun lifted out of exposed
    /// topsoil, cubic metres. Reporting only, like `cloud_rain`: the conservation arithmetic
    /// already has it in `evaporation_out` (and, under the closed budget, in `atmosphere_in`).
    /// A save without it reads 0.
    #[serde(default)]
    pub soil_evaporation_out: f64,
    /// **The Core's draw on the dry season's sky** (ECO-REBALANCE DRY-AIR,
    /// [`crate::water::core_draw`]): vapour the Core took out of the atmosphere store into its
    /// reservoir ([`crate::World::reservoir_m3`]) to hold the dry season's air desert-dry,
    /// cubic metres. Out of the sky, so counted again in `atmosphere_out` (as `reentry_in` is);
    /// into the in-world stores, so an inflow in [`Ledger::net_in`] and the reservoir's in
    /// [`Ledger::expected_reservoir`]. A save without it reads 0.
    #[serde(default)]
    pub core_drawn: f64,
    /// **The wet season's break** (ECO-REBALANCE WET-BREAK, Wrysk 2026-12-14, card
    /// 20261214-s5d48, [`crate::water::core_return`]): of [`Ledger::core_drawn`], what the Core
    /// breathed back out of its reservoir into the atmosphere store once the dry season ended,
    /// cubic metres. `core_drawn - core_returned` is what it still owes the sky. Into the sky, so
    /// counted again in `atmosphere_in` (as `core_drawn` is in `atmosphere_out`); out of the
    /// in-world stores, so an outflow in [`Ledger::net_in`] and out of the reservoir in
    /// [`Ledger::expected_reservoir`]. A save without it reads 0 (and returns all it owes).
    #[serde(default)]
    pub core_returned: f64,
}

impl Ledger {
    pub fn net_in(&self) -> f64 {
        self.rain_in + self.user_in + self.reentry_in + self.core_drawn
            - self.core_returned
            - self.evaporation_out
            - self.outlet_out
            - self.transpiration_out
            - self.displaced_out
    }

    /// What the stores should hold now given the fluxes alone. `stored - expected` is
    /// the raw conservation residual: `free` and `pore` are `f64`, so nothing corrects
    /// it and any term in it is a real leak.
    ///
    /// The **in-world** stores only — free, pore and the aquifer — under either budget.
    /// A closed budget does not change this identity: evaporation, transpiration and the
    /// outlet really did leave free and pore water behind, whether they left the world or
    /// only moved to the atmosphere store.
    pub fn expected_stored(&self) -> f64 {
        self.initial_stored + self.net_in()
    }

    /// What the lumped atmosphere store should hold. Zero for an open-budget world,
    /// which never deposits into it.
    pub fn expected_atmosphere(&self) -> f64 {
        self.initial_atmosphere + self.atmosphere_in - self.atmosphere_out
    }

    /// Every store the world owns, as the fluxes explain it. Under a closed budget every
    /// internal term cancels and this collapses to the water the world started with plus
    /// the user's additions less `displaced_out`: nothing else leaves.
    pub fn expected_total(&self) -> f64 {
        self.expected_stored() + self.expected_atmosphere()
    }

    /// What the cloud store should hold: condensed, less what burned off and what rained
    /// out of it. The vapour is the rest of [`Ledger::expected_atmosphere`]. The cloud is
    /// founded empty.
    pub fn expected_cloud(&self) -> f64 {
        self.condensed - self.cloud_evaporated - self.cloud_rain
    }

    /// What the Core's reservoir should hold: what seeped in and what it drew from the dry
    /// season's sky, less what the pump lifted and what it gave the sky back.
    pub fn expected_reservoir(&self) -> f64 {
        self.core_seep + self.core_drawn - self.core_returned - self.core_pumped
    }

    /// What the Core still owes the sky of its dry-season draw ([`crate::water::core_return`]):
    /// `core_drawn - core_returned`, never under 0.
    pub fn core_owed(&self) -> f64 {
        (self.core_drawn - self.core_returned).max(0.0)
    }
}

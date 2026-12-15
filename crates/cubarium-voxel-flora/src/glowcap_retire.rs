//! **MYC-SWITCH's one-off conversion** (package 4, `design/glowcap-troops-plan-2026-12-14.md`,
//! "Saves", S3 option A). Every glowcap stand of a loaded world dies by the stands' own death
//! path ([`crate::step::die`]: a saprotroph's mycelium, caps and reserve to the litter on its
//! own face), and every glowcap seed cohort falls to the litter where it lay. Only the
//! `glowcap_convert` example calls it, on a copy of a schema 49 save; no game path does.
//! Package 5 (MYC-CLEAN) deletes it with the stands.

use cubarium_voxel::World;

use crate::{DeathCause, Flora, Species, Taken, Trophic};

/// What [`Flora::retire_glowcap_stands`] moved to the litter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Retired {
    /// Glowcap stands killed.
    pub stands: usize,
    /// Their organic matter, mineral and energy at death (energy `energy_density · organic`,
    /// what [`crate::step::die`] hands the litter; the litter's energy cap respires the rest,
    /// booked `heat_out`).
    pub stand_mass: Taken,
    /// Glowcap seed cohorts dropped, and their mass (energy as above).
    pub cohorts: usize,
    pub cohort_mass: Taken,
}

impl Flora {
    /// **Every glowcap stand killed and every glowcap seed cohort dropped to the litter**,
    /// mass conserved through the ordinary books (`deaths`, `heat_out` for energy over the
    /// litter's cap). Converter plumbing: never for a running world's step.
    #[doc(hidden)]
    pub fn retire_glowcap_stands(&mut self, world: &World) -> Retired {
        let view = world.view();
        let mut out = Retired::default();
        let sc = self.config.species(Species::Glowcap).clone();
        assert_eq!(sc.trophic, Trophic::Saprotroph, "the glowcap is the saprotroph");
        let e_v = sc.energy_density;
        let doomed: Vec<usize> = self
            .stands
            .iter()
            .enumerate()
            .filter(|(_, s)| s.species == Species::Glowcap)
            .map(|(i, _)| i)
            .collect();
        let mut log = Vec::new();
        for &i in doomed.iter().rev() {
            let s = self.stands.get(i).expect("a doomed rank");
            let organic = s.material();
            out.stand_mass.add(Taken { organic, mineral: s.mineral, energy: e_v * organic });
            crate::step::die(&self.config, &view, s, &mut self.ground, &mut self.ledger, DeathCause::Starved, &mut log);
        }
        self.stands.remove_at(&doomed);
        out.stands = doomed.len();
        self.death_log.extend(log);
        let cap = self.config.litter_energy_cap;
        for g in &mut self.ground {
            let (mut organic, mut mineral, mut n) = (0.0, 0.0, 0usize);
            g.seeds.retain(|c| {
                if c.species != Species::Glowcap {
                    return true;
                }
                organic += c.organic;
                mineral += c.mineral;
                n += 1;
                false
            });
            g.sprouting_fungus = None;
            if n > 0 {
                out.cohorts += n;
                out.cohort_mass.add(Taken { organic, mineral, energy: e_v * organic });
                crate::step::add_litter_cap(cap, g, organic, mineral, e_v * organic, &mut self.ledger);
            }
        }
        self.refresh_crowns(Some(world));
        out
    }
}

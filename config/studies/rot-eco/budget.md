# ROT-ECO budget, written before submission (2026-10-26)

Prediction, not a decision or measured result. Time below is game time unless marked real.
One game day = 7,200 simulation seconds = 2 real hours at 1x. The requested horizon
is 8 game days (16 real hours at 1x), simulated as fast as labd resources allow.
The slow clock and consumer response, not a liveness verdict, require this horizon.

## Observed whole-web budget

Source: runs/muck-numbers-2026-10-26/report.md and its decoder, colony-on seed 1,
m843–963 (game days 7.025–8.025), plus the saved flora ledger and Ground arrays.
This is one pulsing grown strip, not a stationary multi-seed estimate.
Mixed litter input = 191,019.84 org/game day (8,489.77 kg/game day):
leaf shedding 31,408 org/game day; adult dung 7,771 org/game day; the remainder
151,841 org/game day is other turnover/recycling, not extra leaf fall.
Measured daily fates: rotted 116,690.20 org (5,186.23 kg), fungal uptake
76,242.72 org (3,388.57 kg), direct litter taken 9.826 org (0.437 kg),
stock change -1,922.91 org (-85.46 kg). Output exceeds input because stock falls.
Of outgoing litter, 60.48% rots, 39.52% enters fungi, 0.0051% is taken directly.
The direct take ledger includes all litter eaters; it is not uniquely the shredder.
Mean stock over that game day = 5,304 loose-equivalent voxels = 23,308.6 org
= 1,035.9 kg. Endpoint stock is only 7,249.9 org = 322.2 kg = 1,650 voxels;
the daily census swings 1,476–25,146 voxels. Compare daily means and paired seeds,
not one phase-sensitive endpoint alone.

At the endpoint: soil mineral 60,128.01 mineral units (58,341.56 one game day earlier),
plant stand-owned organic stock 36,020.83 org (1,600.93 kg), excluding Glowcap;
Glowcap 6,219.19 org (276.41 kg), 30,672 stands. There are 52,403 plant stands,
83,075 total stands. Plants fix new carbon; rot exports carbon; this is not a
sealed mass loop. Ground can import mineral when a new site is provisioned.
The litter mineral/organic ratio is 0.02450 at this endpoint. Soil mineral units
are not organic kilograms.

## Rate and quantitative prediction at game days 6–8

Base resolved/authored decomposition is 0.0006885983393755254 per simulation second;
slow is 0.00006885983393755254. Bare half-lives are 0.13981 vs 1.3981 game days
(16.78 vs 167.8 real minutes at 1x). The two configs otherwise match exactly.
Wood and carrion rates remain 0.00006885983393755254 and 0.0001928075350251471 /s.

A transparent central approximation holds input at 191,019.84 org/game day and
fits consumer hazard to observed daily mean stock:
h_eat=9.826/23,308.6=0.0004216 per game day;
h_fungus=76,242.72/23,308.6=3.27099 per game day.
With slow rot hazard 7,200*k=0.4957908 per game day, L=I/(h_rot+h_eat+h_fungus)
is about 50,707 org = 2,254 kg = 11,538 loose-equivalent voxels, 2.18x base's
measured daily mean. Its fates are approximately 25,140 org rotted (1,117 kg,
13.16%), 165,859 org fungal uptake (7,372 kg, 86.83%), and 21.4 org directly
eaten (0.95 kg, 0.011%) per game day; net accumulation approaches zero in this
closure. The response time is 0.27 game day once those hazards exist; real fungal
recruitment can lag. Central forecasting band: mean stock 40,000–90,000 org
(1.78–4.00 tonnes; 9,102–20,480 voxels), fungal uptake 140,000–175,000 org/game day,
rot 20,000–45,000 org/game day, direct animal litter intake 10–50 org/game day.
These bands are alternatives, not independently summable flows; each measured
interval must close input = stock change + all outgoing fates.

If fungal demand cannot expand, hold today's absolute consumers fixed instead:
L_infinity=(191,019.84-76,252.55)/0.4957908=231,488 org = 10,288 kg = 52,677 voxels.
By game days 6–8, a constant-input founding approximation reaches 95–98% of this
stock (9.76–10.09 tonnes); rotting returns toward 60% of input while fungal
uptake stays near 40%. With no consumers the ceiling is 385,283 org = 17,124 kg
= 87,673 voxels; this is a counterfactual, not the expected world.

Central extra litter immobilizes about (50,707-23,309)*0.02450=671 mineral units.
Predict slow soil mineral 57,000–63,000 units around the observed 60,128 baseline,
paired change roughly -3,000 to +1,000, because extra fungal tissue/retained litter
competes with lower direct release. This is a deliberately broad stock forecast:
mineral provisioning, fungal mineral export and plant demand can reverse the sign.
Plant organic biomass predicted 29,000–40,000 org (1,289–1,778 kg), about 80–110%
of the observed base; plant stands 42,000–58,000. Glowcap organic biomass roughly
1.5–2.5x base (9,300–15,550 org), stands 35,000–60,000, if extra litter is accessible.
Do not interpret gross substrate uptake as retained fungal biomass: yield,
maintenance, cap harvest and death recycle/export most of the flow.

Species endpoint anchors and slow-arm predictions (individuals, not acceptance bounds):
| Species | Observed base game day 8.025 | Predicted slow game day 6–8 |
|---|---:|---:|
| littershredder | 75 | 60–150 |
| frondgrazer | 46 | 30–55 |
| lanternjaw | 6 | 3–10 |
| capgnawer | 33 | 40–100 |
| loftstrider | 2 | 1–3 |
| ripple-snail | 41 | 25–60 |
| bellwing | 687 | 400–900 |
| seedporter | 16 | 10–25 |
| Veilhound | 3 | 0–4 |
| tree-guard colony | 35 | 25–45 |
| colonist | 0 | 0 (no arrival is requested) |
More fungi/cap food should most directly help capgnawers. Shredders have abundant
litter already, and their intake is tiny; food alone need not double their numbers.
Nest crowding, mortality and predation can dominate. Lanternjaws may follow small
prey. Plant loss could reduce grazers/nectar consumers; no direct parameter change
protects any population from zero.

## Mechanisms and limits that change the question

Ground mixes dung, leaf fall and other litter; no source tags recover the standing
dung share (flora/src/lib.rs:675–690; fauna bowel deposits as Litter).
Flora decomposition (flora/src/step.rs:4314–4376) releases the same fraction of
litter mineral to Ground mineral and respires organic matter. Shredder feeding
multiplies local litter rot by (1+0.25*fragmentation), fading over 600 simulation
seconds (10 real minutes at 1x); the multiplier is unchanged, so the local rate
is still divided by ten, with slow half-life as short as 1.118 game days at full boost.
Fungi take litter and wood proportionally in their mycelium box, capped by
substrate_uptake_per_s * mycelium * moisture * dt and, with substrate_budgeted=true,
maintenance/construction/reserve demand (flora/src/step.rs:2643–2720). The authored
Glowcap rate is 0.032792100745324404 org/s/unit mycelium; spatial rescaling applies
in the world config. More substrate is not automatically more demand or more fungus.
Shredder diet is contact litter, with competing caps/carrion; its preset litter yield
is 0.47815 and tissue mineral demand can bind (fauna/src/body.rs:2310–2440).
The volume conversion is diagnostic: 22.5 org/kg, 0.10 kg/L for all mixed litter,
1.953125 L per 0.125-m voxel. It does not render a physical litter layer.

Answering roles: shredders and fungi for rising litter; capgnawers for fungal biomass;
grazers for plants; scavengers/decomposers for carrion. Diagnose missing access or
response before proposing rate tuning. Movement is diagnostic, never a rewarded
objective. No production ecology, look, accepted decision, or default is changed.

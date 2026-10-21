---
design_status: exploration
last_reviewed: 2026-10-20
---

# ASTRA-WATER: surface-water flow review

Research and recommendations, not an accepted design decision. Read-only review; this note is the sole authored file. No builds, simulations, captures, code changes, or commits were made.

Reviewed checkout: `3c34f334e9ec07b922f6a4537f6f059e3d8fec42`. Diagnostic branch `water-fade`: `fa3769f5fa28950181fcf9b18739740a4043ed13`. Terrain experiment branch `creek`: `b124c09b20471e2616e84fa0338fd02ac680d2a8`. Branch citations below refer to those revisions, not a future branch tip. The reviewed water implementation files and `terrarium.rs` have no diff against `water-fade`. The existing untracked `d2.log` was not touched. Graft supplied context; Lore's daemon was unavailable. The canon ledger contains no accepted choice of hydraulic algorithm.

## Findings, ranked by severity

### 1. High — the exchange is a level-relaxation rule being used as a discharge law; its steady-flow capacity largely ignores depth

**Yes: sustained inflow can support a mounded free surface, and long shallow-gradient reaches can back water up.** The strongest defect is not that a source has higher water than its surroundings. Flow needs a driving gradient, and a real source can have a small local mound. The defect is how this solver determines the gradient and depth needed to carry a specified discharge.

The production path is `water::exchange` → `exchange_inner` → `exchange_with` → the `cubarium-rules` backend (`crates/cubarium-voxel/src/water.rs:1488–1520,1548–1584`). `exchange_dense` is a test-only reference, not a different live solver (`water.rs:1668–1674`). The operative arithmetic is:

1. Packed full rows inherit the partial surface cell's head, in **cell-height units**. A partial row carries its own `y + free` (`crates/cubarium-rules/src/water/mod.rs:274–325`).
2. Each eligible horizontal row proposes `0.5 * (drive_here - head_there)`, in **cell-volume units**, optionally limited by `free_transfer_cap` (`mod.rs:534–565`; constant at `44–45`). There is no physical timestep, gravity, roughness, wetted area, or hydraulic radius in that expression.
3. All rows sharing a head form one stack. Across each direction, their combined offer is reduced to the **largest amount that any one row could place**: `cap = best / placed` (`mod.rs:614–665`). More submerged rows do not add parallel flow capacity. “One row's worth” means that best row's offer, not a hard maximum of one voxel volume: the displacement walk can place an offer into multiple rows above the receiving cell (`471–530`).
4. Every offer is divided by the number of directions with positive offers, including a downward exit where applicable (`656–687`). Each giver row is then limited by its own contents. Finally, competing incoming offers share the destination's old room (`713–727`). Full neighbours are not simply blocked: water can be displaced upward within their void run, until a roof intervenes (`471–530`).

For one downstream direction, sufficiently wet overlapping stacks, and inactive stock/room caps, this reduces to

```text
Q_face = 0.5 * ΔH_cells * voxel_m³ * substeps * tick_hz
       = 0.078125 * ΔH_cells m³/s                 [0.125 m, 4, 20 Hz]
```

Adjacent-column `ΔH_cells` is also the dimensionless surface slope because horizontal and vertical cell sizes agree. At 10.6 L/s, a one-column-wide reach requires `ΔH_cells = 0.13568`, or **1.696 cm of surface fall per horizontal cell**. A hypothetical 30-face reach operating in this regime needs 0.509 m of total surface fall, regardless of whether its water is two or five rows deep. Wherever the bed falls less than this, depth must increase upstream to supply the missing surface gradient. If extra water cannot increase width or gradient, merely making the channel deeper does not solve its capacity problem. These are algebraic consequences of the code, not a reproduction of the photographed route; wetting fronts, row transitions, side leakage, and caps change the actual profile.

An exact local example makes the source mound explicit. Put a partial source cell on a flat terrace, with four equal lower partial neighbours, no downward room, and adequate receiving room. Let the source-neighbour head difference be `δ`. Each face proposes `0.5δ`, then receives the `1/4` divisor. Total source outflow is only `0.5δ` cell volumes per exchange. A continuously replenished source of `0.06784` cell volumes per substep is balanced at `δ = 0.13568` cells. With the actual once-per-tick injection, expect a periodic substep cycle around a through-flow state, not a literal unchanging snapshot.

**The direction-count divisor is a separate nonphysical throttle.** If one outlet has drop 0.2 and a newly opened second outlet has drop 0.0002, with all other caps inactive, total flow changes from 0.1 to `(0.1 + 0.0001)/2 = 0.05005` cell volumes. Opening a tiny additional escape nearly halves total drainage. A physical face-conductance law should add the second conductance; numerical stability should come from timestep/solver treatment and a necessary stock limiter, not this unconditional division. Four equal exits do not provide four times a single exit's capacity.

The independent `creek` work encodes precisely this limitation: `creek:crates/cubarium-voxel/src/terrarium.rs:2407–2424` derives capacity from width and surface slope; `2453–2464` sizes width from it; `2473–2489` accumulates upstream surface elevation to place an overflow sill. That is a useful description of the present solver, not a physical capacity law. It is an idealized estimate, not an unconditional capacity guarantee, because it omits the other limiters and extra exit directions.

**Why this does not by itself prove the entire 0.61 m is erroneous:** an isolated, unobstructed crest with every neighbour lower and dry would have strong positive offers. The code does not support an arbitrary, motionless deep pile there while a small source alone balances it. The actual bowl, spill route, adjacent heads, source phase, and continuous-versus-falling water must be distinguished. Findings 3–5 identify those qualifications.

### 2. High, separate from the photographed open slope — a long fully flooded roofed connection can remain at unequal levels indefinitely

The four head passes are **not a persistent pressure field advancing four more cells every substep**. Phase A rebuilds both drive buffers from each column's own head (`crates/cubarium-rules/src/water/host.rs:235–242`), then performs at most four horizontal maximum-propagation passes (`247–268`; `mod.rs:408–451`). Only roof-confined full runs transmit this borrowed head (`mod.rs:364–405`).

A concrete code-derived counterexample, with rain, seepage, evaporation, and sources disabled:

- Use solid floor row 0; two open shafts at x=1 and x=14, joined only through full water at y=1 in x=2…13.
- Make rows y=2 through the world top solid over x=2…13, and enclose the outer sides, preventing any over-roof or wraparound bypass.
- Put the left shaft at head 3.5 cells and the right shaft at 2.5 cells. The tunnel's local head is 2 cells. Every tunnel cell is full.
- Four passes carry the high head only to x=5. Near the right shaft, the propagated maximum is the right shaft's own 2.5, not the left shaft's 3.5.
- No offer can enter a full tunnel column: its upward displacement walk finds no room before the roof (`mod.rs:481–489`). The cell beside either shaft has no head greater than that shaft, so neither shaft receives water. Downward cells are full or solid.

Consequently there are no transfers to change the next Phase A state. Repeating the substep repeats the same failure even with sleep disabled. This is an analytical counterexample from the executed rules, not a fixture run. It violates connected hydrostatic equilibrium and would need its own short regression fixture before implementation.

The existing roofed fixture has only four roof columns, x=3…6, and can also wet the roof's top (`crates/cubarium-voxel/tests/core.rs:334–347,367–411`). It cannot establish pressure communication through an arbitrarily long sealed tunnel. The module's general claim that pressure travels further with successive substeps is therefore too broad (`crates/cubarium-voxel/src/water.rs:157–164`). Do not attribute the exposed hill to `HEAD_PASSES`: unconfined surface stacks use their own surface heads.

### 3. Medium — source placement and tick ordering concentrate and pulse the input; passive spring backpressure is absent

`step` runs four infiltration/fall/exchange substeps, then drainage, water table, **spring**, and outlet (`crates/cubarium-voxel/src/water.rs:495–520`). The source is delivered after the last chance to exchange that tick. `emerge` fills one `(x,z)` column upward from the named cell; a full cell redirects injection upward until a solid roof or the world top stops it (`2571–2590`).

At 10.6 L/s, one 0.05 s tick adds 0.00053 m³ = 0.27136 voxels = **3.392 cm of equivalent depth over one column**. This is a real end-of-tick pulse in the state. Splitting delivery over four hydraulic substeps reduces the individual pulse fourfold, without changing the mean flow. It cannot alone explain a persistent 61 cm pool.

There are two source mechanisms. The passive aquifer seep uses `aquifer_head - spring_cell_floor`, not receiving water head (`2550–2568`), so a flooded spring does not push back. The prescribed stream can draw from the aquifer above a stock floor and uses `emerge` irrespective of receiving surface head (`2620–2636`). The reported weather stream rate is the latter's actual delivery and excludes the separate passive seep (`2538–2543,2632–2635`). At a spring high above the aquifer, the passive term is zero; the supplied data do not give the numerical aquifer head needed to independently verify that here.

For a natural seep, using receiving hydraulic head is the appropriate correction. For the deliberately pumped stream, head-independent pumping can be intentional: `design/backlog.md:505–523` records the owner's pump context. Do not “repair” that pump by silently removing its required flow. Give it a finite outlet footprint and a stated boundary condition.

### 4. Medium — terrain intentionally contains water-retaining structures; the diagnostic does not prove a steady, supported mound

**The source sits in a generated bowl, not necessarily on an exposed convex rock crest.** Current `terrarium.rs:2186–2214` selects high, approximately level ground. `2297–2316` explicitly carves a spring pool and places the source at `ys - 1`. `2381–2404` carves the bowl below the surrounding terrain. The wide preset's nominal bowl depth is 0.375 m (`515–516`); the center includes whole-cell geometry, so this is not an exact prediction of its measured depth. The channel leaves near the brim, and the generator builds lips where adjacent terrain falls away (`2315–2338,2355–2370`). Some high-elevation deep water is therefore expected because its **local bed is a basin**.

The `creek` branch adds explicit plunge bowls/rims (`creek:…/terrarium.rs:2940–2947,3043–3050,3059–3094`) and an overflow sill calculated from the current exchange capacity (`2620–2661`). Those structures are terrain choices. A valid solver must retain water behind genuine sills; it must not drain through a voxel wall merely because the lake is far below. Conversely, building broader channels or higher banks to accommodate a broken flow law is not a solver fix. The photographed world is not established to be a `creek`-branch world.

The supplied readout is useful evidence of stored water, with important limits:

- `water-fade:crates/cubarium/examples/water_fade_stills.rs:73–87` sums **all** free fractions from the top wet cell down to the first solid, including dry gaps and partial falling rows. The result is column water volume divided by cell area. It equals pool depth only for a supported, packed column. It is not a measurement of continuous depth or hydraulic surface head in a falling stack.
- The label “flows” is `!water_column_asleep`, not measured discharge (`127,145–146`). The getter only returns the sleep flag (`water-fade:crates/cubarium-voxel/src/world.rs:1748–1751`). Zero sleeping columns rules out frozen sleepers as the immediate explanation; it does not demonstrate nonzero accepted flow in every column.
- Lake “surface y” is the modal **top wet row**, omitting fractional fill (`121–126`). The hill profile chooses the wettest column independently in each x band (`163–166`); those points need not lie on one downstream streamline.
- A minute-zero founding snapshot, even with water stepped every tick, establishes neither a stationary profile nor its source/outlet balance. I inspected the supplied PNG; it cannot resolve hidden rims, packed fill, or the three-dimensional drainage route.

Thus the **mechanism defect is established by code**, while the fraction of each reported depth attributable to it remains unmeasured. The next useful diagnostic is a short supported-surface profile along the actual connected route: bed and sill elevations, packed surface head, detached water volume, actual accepted face flows, injection before/after the tick, and change in stored water. It does not require a long ecology run.

### 5. Medium — transport speed depends on voxel size and iteration count, and steep drops are not represented hydraulically

Sideways offers inspect a neighbour at the **same row**; a dry neighbour's head is that row's floor (`crates/cubarium-rules/src/water/mod.rs:549–563`). A thin film sees the same initial horizontal drop into dry air whether the neighbouring ground is one or twenty rows below. The drop becomes visible through successive falling states, not through a face flux using the downstream bed/free surface and momentum. This makes short terraces, corners, and cliffs materially affect the transit inventory.

`fall` moves water one row per call, using the old wet-row set (`column.rs:276–308`), without acceleration. The exchange then also offers downward (`mod.rs:568–584`). Therefore “one cell per substep” in the module doc describes the fall pass, not an absolute bound on a parcel's movement through the complete fall-plus-exchange substep: the latter can move some of that parcel a second row. Neither phase is a gravity-driven jet.

The absence of `dt` in the exchange means doubling `water_substeps` doubles the ideal capacity in finding 1. At fixed physical width B and slope, there are B/Δx parallel columns, so that capacity scales as **B Δx² / Δt_sub**, not as a grid-independent physical discharge. In contrast, infiltration explicitly uses `sub_dt`, and source rates use the tick duration (`water.rs:501–508,2268,2566,2632`). Increasing substeps is therefore a change to the water model, not merely a more accurate integration. Coarse water scheduling additionally skips exchange ticks (`495–512`) while accumulating source/drainage rates; it is not the cause reported here, where `water_every = 1`.

### 6. Lower severity / limits of attribution — soil refusal is plausible, conservation is approximate, and documentation contains stale claims

Infiltration is vertical, into the top layer directly below a wet cell, capped by conductivity and receiving pore room (`crates/cubarium-voxel/src/water.rs:2254–2260,2287–2308`). Saturated soil refusing additional water is physically reasonable; it explains runoff production, not why lateral runoff needs excessive depth. Unsaturated layers above a low-conductivity layer can fill while waiting for its drainage. The reviewed rule has no lateral perched-groundwater field. Drainage only runs after all hydraulic substeps, so newly available pore room is not reused until the next tick (`495–518,2459–2529`). That splitting introduces a small storage/phase delay, not an established explanation for metre-scale head buildup. Also, water above bedrock drains into the lumped aquifer (`2502–2503`); it is not automatically trapped forever.

The exchange conserves by matching accepted debits and credits, to floating-point rounding (`mod.rs:710–748,803–828`; `host.rs:307–345`). Destination room is measured before simultaneous outgoing transfers, which can over-restrict transit; open full stacks partly avoid that through displacement. `commit` clamps the final fill, so “exact conservation” is not a bitwise mathematical guarantee. No significant mass leak was demonstrated in this review. A replacement should retain paired transfers and check residuals rather than use deletion/clamping as its normal positivity strategy.

`design/backlog.md:42` still says the closed surcharged passage does not settle flat. Later source documents the stack-cap repair (`water.rs:134–146`; `tests/core.rs:367–378`). That historical backlog statement is **not** evidence that the particular repaired fixture still fails. Finding 2 is a different, longer fully blocked connection. Likewise `config.rs:103–105` describes an obsolete instant region equalization, and the water module's broad “no oscillation” and pressure-travel descriptions should not be treated as numerical guarantees.

## Proposed invariants and physical checks

These are review recommendations, not newly accepted requirements. Define bed elevation b, supported depth h, free-surface elevation η=b+h, and discharge Q separately.

| Property | Appropriate scope | Current law |
| --- | --- | --- |
| Every internal volume removed has an equal volume credited; external sources/sinks are booked | All transfers, including soil, aquifer, source, waterfall, and solver interfaces | Structurally supported to rounding; not bit-exact |
| Nonnegative volume, finite values, void capacity respected, no crossing solid barriers | Every substep | Addressed by stock/room caps; preserve without silently discarding overflow |
| Connected resting water has a common hydraulic head, up to a stated tolerance | Genuine hydraulic connection; no disconnected pools below a sill | Open pools relax; finding 2 gives a confined counterexample |
| Outflow in a diffusive model follows decreasing η; adding a downhill outlet must not reduce existing unconstrained conductance | Friction-dominated surface flow | Open-row offers use the right head sign, but face-count division violates the second part |
| Depth adjusts so a specified Q can be carried by the wetted cross-section | A reach with specified width, roughness, slope and boundary levels | Broken by the depth-independent stack cap; no calibrated Q(h) relation |
| An unsourced exposed crest drains to a negligible retained film | No bowl, sill, inflow, capillary retention, or pressure supply | Generally drains; min-spread/deadband leave tiny residuals; “exactly zero” is too strong |
| Reducing dt or refining cells converges to the same physical solution | Same geometry, sources and material parameters | Violated by the current per-substep coefficient |
| Reflection and grid-seam symmetry, and equivalent serial/parallel physics | Within float accumulation tolerance | Existing architecture supports these; avoid order-sensitive competing writes |
| At rest, both volume and momentum/face flow are quiet before sleeping | Any future momentum-bearing solver | Current volume/proposal-only sleep logic would be insufficient |

**Do not require water depth to decrease monotonically downstream in general.** Depth can increase as the bed falls, in a pool, or behind a downstream control. Even free-surface elevation can rise through a hydraulic jump or deceleration; the dissipative constraint is on total energy head, including velocity head, absent pumps. Monotonically decreasing η is appropriate for the proposed friction-only diffusive approximation and smooth downhill reaches, not a universal law for all water. A spring mound is not itself forbidden. An exposed unsourced crest cannot retain a macroscopic pool without some retaining mechanism.

For a broad, approximately uniform reach, Manning gives the useful benchmark

```text
Q = (1/n) A R^(2/3) sqrt(S_f)
h ≈ [Q n / (B sqrt(S_f))]^(3/5)       [wide rectangular approximation R ≈ h]
```

This explicitly depends on wetted area and hydraulic radius. [USACE's uniform-flow reference](https://www.hec.usace.army.mil/confluence/rasdocs/ras1dtechref/6.5/stable-channel-design-functions/uniform-flow-computations) supplies the relation; the following numbers are my illustrative calculation, not calibrated terrain predictions. At Q=0.0106 m³/s, n=0.04 s/m^(1/3), and S=0.25, widths 1 m and 0.5 m give approximately **1.44 cm and 2.18 cm**. A nominal one-cell width gives about 5 cm under the wide-channel approximation, but sidewalls then matter substantially and A/R should be used directly. Very rough voxel steps and steep falls also exceed uniform-flow assumptions. “A few centimetres” is a sensible scale check, not enough information to assign every pictured cell a target depth.

The default deadband is `1e-6` cells (`config.rs:210–211`) and minimum spread depth is `1.25e-7 m` (`water.rs:190–207`). At this resolution both are around 0.125 micrometres. Neither directly explains 0.13–0.61 m depths; actual runtime settings should still accompany a reproduction.

## Fix options

All options must debit and credit a single accepted face volume, preserve solid connectivity, and keep fractional water depths. The existing f64 fractions can represent centimetres in a 12.5 cm cell; integer terrain does not require integer water depth. Performance statements below are complexity estimates, not benchmark results.

### A. Depth-dependent diffusive-wave conductance

Replace the stacked per-row offer with a **single cross-section flux per connected face**, for example

```text
Q_f = (A_f R_f^(2/3) / n_f) * sign(η_i-η_j) * sqrt(abs(η_i-η_j)/L_f)
ΔV_f = Q_f * Δt
```

For a wide face, A_f≈B_f h_f and R_f≈h_f, giving the requested h^(5/3) dependence. Reconstruct h_f above the actual face sill from the upstream surface; do not use `min(h_i,h_j)`, which blocks wetting a dry neighbour. A blocked or roofed opening needs its actual connected aperture, not the whole top surface. In 2D, a vector-gradient formulation avoids treating diagonal gradients as independent complete Manning speeds. This is a friction/pressure balance, not an inertial model. [USACE's diffusion-wave derivation](https://www.hec.usace.army.mil/confluence/rasdocs/ras1dtechref/6.0/theoretical-basis-for-one-dimensional-and-two-dimensional-hydrodynamic-calculations/2d-unsteady-flow-hydrodynamics/hydraulic-equations/diffusion-wave-approximation-to-the-shallow-water-equations) states that restricted scope.

**On screen:** flow-carrying depth responds strongly to depth/width/roughness, so shallow channels can carry the stream without building the same artificial upstream head. Real pools remain. No sloshing or physical jets are gained. Simply multiplying today's offers by depth while retaining its unconditional stack/face damping is not this model.

**Stability:** positivity limiting alone prevents negative water but does not ensure a credible rate or stable head relaxation. An explicitly frozen conductance has diffusion scale `D ≈ h^(5/3)/(n sqrt(|S|))` in m²/s. A conservative square-grid estimate is `Δt Σ_f D_f/Δx² ≲ 1`, or `Δt ≲ Δx²/(4D)` for equal faces. This is an illustrative frozen-coefficient bound; the nonlinear flux Jacobian and depth dependence require their own bound. At Δx=0.125 m, n=0.04, S=0.25, the estimate is 0.027 s for h=0.03 m but only **0.0025 s for h=0.125 m** and **0.000178 s for h=0.61 m**. Near a flat lake the unregularized square-root slope law is even stiffer. The available 0.0125 s substep therefore cannot be assumed safe everywhere. Use adaptive subcycling or a conservative semi-implicit head solve with convergence/positivity control; regularize the zero-gradient friction limit explicitly. Merely capping every face back to today's relaxation recreates the original hydraulic bottleneck.

**Cost/compatibility:** explicit fluxes are O(active faces), with powers/square roots; implicit treatment adds neighbour iterations and barriers, potentially most expensive in deep flat water. Work can be partitioned by columns. No persistent momentum is needed. Spill elevations and equilibrium levels should remain; relaxation times, transient basin splits, width formulas, and sleeping thresholds change. A top-surface-only implementation breaks caves/U-tubes; keep a separate confined treatment or represent each connected void run. It does not fix finding 2 automatically.

### B. Conservative shallow-water dynamics; virtual pipes as a simpler approximation

Use water depth/volume and horizontal momentum on exposed supported surfaces, with one shared numerical flux on each face, a bed-source treatment that preserves a lake at rest, wet/dry positivity, and friction. A basic first-order finite-volume shallow-water scheme is enough to start; high-order reconstruction is not necessary to fix this defect. Published CPU implementations provide useful reference designs, including [LISFLOOD-FP 8.0](https://gmd.copernicus.org/articles/14/3577/2021/gmd-14-3577-2021.html).

A virtual-pipe/local-inertial alternative stores signed face discharge and updates it approximately as `dQ/dt = g A_f (η_i-η_j)/L_f - friction`, then applies conservative continuity. Its cross-section and units must be explicit; just retaining the previous frame's arbitrary offer is insufficient. It omits advective momentum, so it is less trustworthy on steep, fast transitions. [The improved subgrid-channel paper](https://gmd.copernicus.org/articles/16/3291/2023/gmd-16-3291-2023.html) describes local-inertial equations and the need for stabilization.

**On screen:** thinner moving streams, propagation and deceleration consistent with their speed, and possible waves/jumps, rather than depth serving mainly as a reservoir for artificial head. A real impounded spring pool remains deep. Neither a heightfield SWE nor a pipe graph alone gives a volumetric waterfall or pressurized cave: those need explicit interfaces.

**Stability at this resolution:** for a usual explicit 2D SWE discretization, use a scheme-appropriate bound of the form

```text
Δt [(|u|+sqrt(g h))/Δx + (|v|+sqrt(g h))/Δz] ≤ C_safe
```

Taking C_safe=0.5 is a conservative design example, not a theorem for an unspecified integrator. At 0.0125 s and 0.125 m cells, the left side is `0.1*(|u|+|v|+2sqrt(gh))`. At rest it is 0.108 at 3 cm, 0.221 at one voxel, **0.489 at 0.61 m**, and 0.626 at 1 m. With u=1 m/s and h=0.61 m it becomes 0.589: four substeps are already insufficient for that example. A two-metre-deep stationary pool gives 0.886. Select substeps from the maximum actual characteristic speed; do not claim fixed four is universally stable. Treat strong shallow-water friction semi-implicitly and include the inlet's post-injection depth in timestep selection. [USACE distinguishes the smaller timestep requirements of explicit SWE](https://www.hec.usace.army.mil/confluence/rasdocs/r2dum/6.3/running-a-model-with-2d-flow-areas/selecting-an-appropriate-grid-size-and-time-step).

My broad-channel examples above give u≈0.74–0.97 m/s and Froude numbers near 2. That is a warning against assuming inertia is negligible on this slope. A local-inertial pipe model has gravity-wave restrictions too, plus scheme-dependent damping/positivity limits; volume clipping is not an alternative to those checks. A truly pressurized incompressible pipe network also needs a pressure/continuity solve, not a handful of maximum-head passes.

**Cost/compatibility:** O(active surface faces) flux and column-gather passes, with extra momentum/face-flow storage and CFL reduction. Surface work can be cheaper than visiting every submerged voxel, but that is not established here. Adaptive substeps can dominate cost in deep or fast water. A column can have multiple exposed/roofed void runs: one global height per `(x,z)` is not enough. Sleeping must require negligible momentum and flux, not just unchanged volume. Save state changes if momentum is persisted. Spill thresholds, resting U-tube levels, reflection symmetry, and conservation remain valid checks; old one-second convergence and transient split assertions need review. Preserving roofed connections is a substantive part of the design, not an optional visual detail.

### C. Spread and substep the spring boundary

Apply the same total source volume at each hydraulic substep and distribute it over a small, physically connected outlet footprint, with weights representing the outlet. Debit only accepted total volume; leave refused water in the source store. Do not scatter water across walls or directly down the route, bypassing transport.

**On screen:** a smaller spike/pulse at the source and potentially several thin outlets. This changes the source footprint and may help the immediate appearance. It **does not repair channel conveyance**, exit-count throttling, cliff transport, or pressure communication. The normal spring bowl may still retain most of its water.

**Stability/cost/compatibility:** O(footprint size), negligible additional storage, no new propagation CFL by itself. Injection raises depth and must be included in whichever flow solver's next stability estimate. Existing source conservation/roof-blocking behavior must remain (`crates/cubarium-voxel/src/water.rs:2571–2590`); tests that assume a single source column or its plume change. With today's exchange, the same downstream numerical limiters remain. This is an adjunct, not the recommended standalone fix.

## Recommendation and bounded verification

**Recommend B: a conservative shallow-water surface solver with explicit voxel interfaces, accompanied by substep source delivery.** The surface law is the root problem. The slope's plausible centimetre-scale flow is fast enough that momentum matters; simply increasing `FLOW_PER_SUBSTEP`, removing its caps, widening terrain, or spreading the source does not give a defensible discharge law. A naive explicit Manning replacement has a severe timestep problem in deep, nearly level pools. A stabilized virtual-pipe model is a reasonable lower-cost prototype, but should not be mistaken for full steep-slope dynamics.

The practical boundary is a supported connected water run, not an individual filled voxel. Keep voxel materials, soil, volume accounting, and the ability to have stacked void runs. Compute each face flux once, then gather it into disjoint column updates. Give open surface edges, roofed connections, and waterfall interfaces **exclusive ownership** of transfers. At a ledge, debit the surface once and deliver to falling-water cells at the lip; do not also deposit the same water directly in the lower pool. Across a roofed connection, use a shared conservative interface to a confined solver. A staged implementation can temporarily retain the current confined mechanism, but must explicitly retain finding 2 as an unresolved limitation; it cannot claim complete hydrostatic correctness until a connected pressure/continuity treatment replaces the four-pass cutoff. Changing the surface path must not accidentally remove existing U-tube transport.

Use physical roughness and source geometry as stated parameters, not values tuned to reproduce today's screenshot. Store fractional water; derive rendering from supported surface plus falling water so the visual can show the thinner stream. The hydraulic fix should not be a renderer-only disappearance of water.

Before any long world run, a small set of short, purpose-built checks would settle the important questions:

1. A source-free convex crest drains with conserved water; a real bowl retains exactly its geometric storage below the sill. Separate supported and detached water in the diagnostic.
2. A smooth test reach at several Q/widths approaches an independently calculated normal-depth scale where the approximation applies. Increasing depth/cross-section increases conveyance at fixed slope. Opening a second tiny outlet does not halve the first outlet's unconstrained flow.
3. Halving dt preserves the physical result within discretization error. A cell-size comparison uses the same metric geometry and sources, not the same voxel counts.
4. A resting lake over steps stays resting, and no water crosses an unreached sill. Retain the existing spill cases (`tests/core.rs:74–121`), U-tube levels (`228–245`), roofed cases (`334–411`), and symmetry/conservation checks. Treat the one-second U-tube assertion as an old performance/model expectation, as its own comment says (`451–454`), not immutable physics.
5. Add the long sealed-tunnel counterexample in finding 2. Confirm that sleep is equivalent to awake integration in an actually resting state and does not suppress through-flow with unchanged storage.
6. For seed 1, record only a short post-founding sequence: the actual source/route, packed surfaces, local sills, cross-section fluxes, source pulse, total transit volume, and ledger residual. Establish whether the state is still accumulating. Compare at the same physical inflow and terrain before changing either.

These checks were not run in this review. The present evidence establishes the incorrect conductance mechanism and a separate confined-pressure counterexample, while leaving the exact decomposition of the photographed water depth open.

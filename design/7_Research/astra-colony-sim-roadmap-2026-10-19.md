---
design_status: exploration
last_reviewed: 2026-10-19
decision_refs: []
---

Build a small colony-sim game whose settlement consumes the same finite resources as the surrounding ecology.  
First prove three colonists can harvest, haul, eat and build, and that overharvesting creates an understandable, recoverable shortage.  
Reuse Cubarium's ecology, Rust simulation, Godot shell and renderer; jobs, inventories, production and colony progression still need building.  
Earn the larger map through measured scaling work, then add a small branching tech tree; local terraforming is an option, VR a separate project.  
The first choice for Wrysk is whether the game centres on a few identifiable colonists or a large population managed through production and services.

# Astra: a roadmap to a colony-sim prototype

Independent research, not a decision or implementation brief. This is path 2: a colony-sim game on a larger living landscape, where extraction changes the ecology. “Colonists” is a placeholder for its people; the tree-guard animal lineage is a separate use of “colony.” No coordination with the other draft was undertaken.

Evidence snapshot: checkout `c2a93eb2`, with the scale ledger read on 2026-10-19. The ledger describes additional branch work; “built” is not “merged.” Graft located current code and the relevant spans were inspected. Lore's daemon was unavailable. Web search worked; the comparisons below cite developer or publisher sources. No simulations, builds, captures or performance measurements were run for this report.

## 1. The game to prove

Minute to minute, the player marks a harvest area, places a building, changes job priorities and checks why a colonist cannot finish something. Colonists find a route, collect actual material, carry it home, turn it into food or construction stock, and meet their needs. The player watches nearby vegetation and animals respond, then decides where the next load should come from.

Over an hour, the player grows a viable settlement and chooses how it will get its next supply: take more from a productive patch now, spend labour reaching another patch, use a less convenient material, or invest in recovery. Harvesting reduces stocks that wildlife and future growth also depend on. A full storehouse can therefore conceal a worsening supply landscape. The central tension is **a useful short-term gain against a specific future dependency**, not a generic pollution penalty for building anything.

Optional terraforming adds another route: redirect water, reopen a habitat connection or restore growing ground. Each intervention changes who can live where and has an intake, output and cost. It need not become planetary atmosphere engineering. Start in an inhabited landscape; a wholly barren opening would postpone the very ecology the player is meant to affect.

Suggested prototype destination: a finite desktop scenario, roughly 6–12 colonists, several production chains, a handful of meaningful technologies and one environmental difficulty. A player should be able to save, return, diagnose a shortage and recover or deliberately start again. Population and session length are proposals for testing, not accepted targets. A small settlement on a large map still qualifies: wildlife, catchments and travel can justify the space without hundreds of colonists.

### The hook needs one convincing causal chain

Start with direct competition: fruit collected by colonists is no longer available to its existing eaters. Then connect a longer chain: removing a woody food plant yields construction material but removes its future fruit and habitat. Both effects should come from real stock and habitat changes. Do not initially promise an extra consequence, such as loss of seed dispersal, unless the selected species' actual mechanism supports it.

The first player-facing inspector needs only a few useful facts: stock available here, recent harvest, recent regrowth and other consumers. “This patch is being emptied faster than it replenishes” is useful. “Ecology health: 43” hides the question. Distinguish recorded facts from forecasts; a trend estimate is not a reliable date of ecosystem collapse.

The difficult part is timing. Today's ambient clocks include hours-long development and reproduction. A 20-minute play session cannot depend on observing a complete new tree generation. Use a starting world with relevant stocks and age structure already present, immediate depletion as the first consequence, and fixed-step fast-forward for slower effects. If even that is too slow, discuss a separate game scenario's ecological parameters with Wrysk. Do not secretly accelerate isolated processes or replace ecological decline with a scripted punishment. [Fidelity inventory, §0](fidelity-map-2026-10-18.md); [behaviour design, §6](../behaviour-ai-2026-10-11.md).

## 2. What the other games suggest

The descriptions in the second column come from the linked sources. The last column is my design inference for Cubarium, not a claim that those games implement Cubarium's ecology or architecture.

| Reference | Relevant precedent | Recommendation for this prototype |
| --- | --- | --- |
| [RimWorld, official overview](https://rimworldgame.com/) | Individual backgrounds, needs, relationships and injuries make a small group consequential; an AI storyteller supplies events. | Give each colonist a name, a visible current task and a small difference in capability. Defer the relationship simulator and storyteller. Ecological consequences should provide the first stories. |
| [Dwarf Fortress, publisher description](https://store.steampowered.com/app/975370/Dwarf_Fortress/) | Construction, materials, digging and water diversion coexist with individual dwarves and an unusually broad simulation. | Borrow consequential excavation and material handling. Do not treat its accumulated breadth—anatomy, civilizations, cultures and hundreds of materials—as a prototype checklist. |
| [Oxygen Not Included, Klei](https://www.klei.com/games/oxygen-not-included) | Oxygen, warmth and sustenance are interdependent survival constraints. | Make a few dependencies physical and understandable. Cubarium already has water and living stocks; it does not need a gas-and-heat simulation merely to resemble this reference. |
| [Timberborn, developer description](https://store.steampowered.com/app/1062090/Timberborn/) | Drought, storage, irrigation, dams and terrain changes connect settlement planning to water. | This is the closest precedent for an optional local terraforming loop. Begin with one channel or intake whose benefit here can cost water elsewhere. Defer stacked cities and a large automation catalogue. |
| [Frostpunk, developer description](https://store.steampowered.com/app/323190/Frostpunk/) | Survival resource management competes with decisions about work, food and social welfare. | Put a comprehensible pressure on a shared resource: preserve tomorrow's food source or finish today's shelter. Defer laws, politics and moral-choice event writing until that physical tradeoff works. |
| [Against the Storm, progression design notes](https://eremitegames.com/progression-update/) | The developers describe adapting to the available blueprint choices as a central principle and discuss the risk of frustrating resource/building combinations. | Encourage different supply strategies in different habitats. Guarantee a viable starting chain; do not use random unlocks to make the prototype's food source unusable. A roguelite reset cycle is optional, not inherent to this idea. |
| [Songs of Syx, official site](https://songsofsyx.com/) | Large populations and big maps accompany automated routine work and broader settlement management. | Make population scale an explicit product choice. Its management emphasis is a different starting point from three identifiable colonists; do not accidentally promise both at once. |
| [Factorio, research and technology design](https://www.factorio.com/blog/post/fff-376) | Research can unlock through concrete discovery or production triggers, addressing the awkwardness of researching processing before encountering the material. | Let a discovery introduce a branch, then require labour and materials to develop it. Start with a small dependency graph, not an elaborate science-pack factory. |
| [Terra Nil, developer description](https://store.steampowered.com/app/1593030/Terra_Nil/) | Habitat restoration culminates in recycling the player's infrastructure and leaving the landscape. | Borrow the satisfaction of visible recovery and infrastructure removal. A permanent settlement has continuing demands, so restoration cannot simply mean erasing every building. |
| [The Planet Crafter, developer description](https://store.steampowered.com/app/1284190/The_Planet_Crafter/) | Machinery changes heat, oxygen and pressure as a barren planet becomes habitable. | Keep this as a distinct possible ambition. Global progress variables and planetary transformation would require new systems and could obscure Cubarium's stronger local ecological hook. |

## 3. Inventory: reusable foundations and missing game systems

**Exists** means a usable underlying mechanism is present, not that a colony feature is complete. **Partial** means a relevant foundation exists but integration or essential behaviour is absent. **Missing** means no working colony implementation was found in the inspected session/edit interfaces and application documentation. This is a scoped assessment, not a proof that no experimental code exists anywhere.

Sizes describe the remaining prototype work: **S** a narrow feature; **M** a bounded subsystem; **L** several coupled subsystems; **XL** architectural work with substantial uncertainty. They are relative effort, not calendar estimates. Rows overlap and must not be added into a schedule.

| System | Status; remaining size | Reuse and gap |
| --- | --- | --- |
| Living terrain, water, plants and animals | **Exists; M integration** | `crates/cubarium-voxel*` and [README](../../README.md) provide the living substrate. The [roles review](../ecology-roles-2026-10-09.md) documents real limiting-factor problems; neither it nor a working renderer proves a balanced game ecology. |
| Soil water and groundcover | **Partial; L already in flight** | [Scale ledger](../../.claude/ledgers/scale.md): WATER-TABLE merged; groundcover field core on a branch, default off, with spread, grazing and presentation still incomplete at this snapshot. Reuse that direction through resource queries, not colonist code tied to individual turf stands. |
| Colonist bodies and needs | **Missing; M** | Animals offer precedent for motion and finite food/water use. Add colonist identity, carried stock, hunger, thirst, fatigue and simple health. Colonist duties and equipment are not an animal lineage configuration. Social relationships, reproduction and detailed injury are later choices. |
| Job generation, allocation and execution | **Missing; L** | Add work orders, priorities, reservations, reachable work positions, interruption, retry and clear refusal reasons. Animal intent/skill ideas are useful patterns, not a delivered hauling or construction scheduler. [Behaviour design, §§2, 5](../behaviour-ai-2026-10-11.md). |
| Colonist navigation | **Partial; L** | Terrain support graphs and fauna movement exist. S0–S2 are merged; S3 is branch work. A colonist still needs its own clearance/wading rules, goal routes, work approach positions and responses to edits or blocked access. [Pathfinding plan, §§1, 9–11](../pathfinding-plan-2026-10-18.md). |
| Other units and ecological roles | **Partial; M per new role** | Existing wildlife already supplies grazers, predators, fruit consumers and decomposers. No extra commandable unit is necessary for the first slice. A specialised carrier, caretaker or survey unit would need its own purpose, movement, needs and presentation. The proposed tree-guard animal is not an available colony workforce. |
| Harvesting and ecology-to-inventory transfers | **Partial; L** | Biological feeding and developer organism edits exist. [Edit API](../../crates/cubarium-voxel-sim/src/edit.rs), lines 174–425 and 1081–1114, supports placement/removal/manipulation; it does not establish inventory-aware harvest yields. Add finite withdrawal, provenance, competition and explicit destinations. |
| Items, containers and hauling | **Missing; L** | Add item definitions, stack quantities, ownership/location, capacities, reservations and transfers. Water should retain a volume unit. Loose, carried, stored and installed material must remain distinguishable. |
| Crafting and production | **Missing; M–L** | Add a few recipes, input reservation, labour, outputs, by-products and cancellation. Power is unnecessary for the first hand-operated workshop. Recipe completion must not delete material without an accounted destination. |
| Buildings and digging | **Partial; L** | Terrain/material edit foundations and the [edit invalidation plan](../pathfinding-plan-2026-10-18.md) exist. Buildings need footprints, construction stages, material costs, work access, occupancy, water interaction and deconstruction. Terrain editing is not yet a paid colonist job or a complete building system. |
| Research and technology | **Missing; M** | The [September game roadmap](../game-roadmap-2026-09-16.md) is exploration. Add a small data-defined prerequisite graph, research work/material cost, unlock state and UI. Do not count a written science-tree idea as implementation. |
| Terraforming | **Partial substrate; L local / XL planetary** | Real water and editable terrain are useful foundations. Devices still need intake/outlet semantics, operating costs and controls. Regional groundwater is future work; per-column soil water does not prove independent catchments. [Scale review, §2.4](astra-scalability-2026-10-18.md). |
| Threats and events | **Partial; M** | Wildlife and weather already affect the world. Colonist danger detection, injury/recovery, alerts and a playable disturbance need integration. Raiders, factions and a storyteller are missing and unnecessary initially. |
| Application and world renderer | **Exists; M integration** | Godot owns application/UI; Rust draws the world under D-0005. [Godot app](../../game/README.md), [world view](../../game/world/README.md), `cubarium-session`, `cubarium-godot`, `cubarium-gpu`. New game state must appear through this boundary. |
| Colony controls and information | **Partial; L** | Save slots, field guide, inspection, time controls and developer metrics exist. Add selection/designation, build ghosts, orders, inventories, job blockers and ecological explanations. Use [D-0006's UI language](../ui/design-language.md); new layouts and assets remain Wrysk's taste decisions. |
| Movable perspective camera | **Missing in inspected API; L** | Current `set_camera` accepts zoom, a 2-D centre and screen size, and the bridge returns a raster. Perspective needs a renderer path, coherent picking, visibility, depth/occlusion and camera controls. [Renderer](../../crates/cubarium-godot/src/renderer.rs), lines 118–152; [scale review, §1.5](astra-scalability-2026-10-18.md). |
| VR | **Missing; XL, optional** | No verified stereo/head-pose path. It needs a platform experiment around the Rust renderer, frame handoff, latency and interaction. “Godot supports VR” does not make the existing CPU raster bridge VR-ready. |
| Save/load | **Partial; M, then L for scale** | Whole ecological worlds and app slots exist. [Session save](../../crates/cubarium-session/src/session.rs), lines 1632–1678, clones layers before an asynchronous write. Add colonists, inventories, buildings, jobs and research to one coherent save; address clone pauses and peaks as maps grow. |
| 512²-class maps and larger | **Partial; XL** | Chunked routes are progress, not chunked world storage or proven large-map gameplay. Remaining costs include animal sensing, founding, publication, edit invalidation and saves. See [scale ledger](../../.claude/ledgers/scale.md) and [architecture proposal, §2](astra-scalability-2026-10-18.md). |
| Inspectors and balancing tools | **Partial; M** | Session queries/history/vitals, headless world tools and [labd](../lab-daemon.md) exist. Add resource flow, job/route failure, travel time and recovery readouts. A colony scenario runner is an extension, not a second simulation. |

### Important source corrections

[architecture.md](../architecture.md) is a September 11 leaning document describing the earlier surface/CPU-renderer direction. [implementation-plan.md](../implementation-plan.md) explicitly marks itself deprecated. [ecology.md](../ecology.md) supplies useful accounting and feedback ideas but describes an older producer-pool design. These do not establish the present voxel implementation or its limits. D-0005 supersedes D-0004, including older wording still present in the Godot README. D-0006 governs the game menus, not analytical overlays on the ambient cube. [Active ledger](../0_Canon/DECISIONS.md).

The fidelity inventory also predates the merged water-table and route changes. Do not reuse its dense-pore memory figures as today's measurement. Its useful principle is to identify each field's consumers before cutting detail. The later scalability review corrects its overly broad off-screen simulation analogy. Camera visibility may choose drawing; ecological activity must choose simulation detail. Learned brains are parked under the behaviour document's October 18 update; this roadmap needs no training restart.

## 4. The smallest coherent game model

### Colonists and orders

Start with three named colonists sharing one body/movement profile. Give them the same basic capabilities, with at most a small difference in work preference or speed. Orders are settlement-level designations with optional priority per colonist; use direct “move here” primarily for rescue and inspection. Hunger, thirst, rest and immediate danger can interrupt work with an explained reason.

The job sequence is concrete: find eligible work → reserve target/material/work position → walk → perform → carry/deliver → release reservations. Initially use a simple deterministic priority order and an estimate of travel cost. Do not build a general planning AI. A fruit already eaten by wildlife, an unreachable work face, a full store or a removed building are normal cancellations/retries, not exceptional crashes. Save enough job state to resume or safely replan without duplicating a carried load.

Keep colony state in Rust alongside the ecology under the session boundary; Godot submits commands and displays facts. Whether this deserves a new crate is an implementation choice, not a prerequisite. The essential contract is that completed work and ecological consumption settle against the same current stocks. The inspected [session query/edit boundary](../../crates/cubarium-session/src/session.rs), lines 931–935, 995–1061 and 1522–1540, is a starting point, not an existing game authority layer.

### Materials should carry a tradeoff, not merely a colour

The following are candidate recipes and uses. Source stocks exist in the ecology; their edibility for colonists and their industrial properties are new game assumptions to choose and implement.

| Candidate resource | Source and use | What taking it changes | Earliest useful stage |
| --- | --- | --- | --- |
| Fruit | Existing fruit-producing vegetation; prepare a ration | Competes with wildlife for a finite food stock; taking reproductive material may also matter where the actual seed mechanism supports it | First slice |
| Structural biomaterial | Tissue from selected woody plants; make a simple building component | Sacrifices a living producer and its future outputs/habitat; any remainder must go to litter/dead wood or another named stock | First slice |
| Water | A reachable surface source; drinking and later processing | A real withdrawal with a specified return/export; storage buffers demand but does not create supply | First slice |
| Dead wood | Existing dead-wood pools; alternative component input | Reduces substrate supporting the decomposer pathway; scavenging is not impact-free | Production expansion |
| Litter and process residue | Existing litter plus new workshop/food waste; soil return or a processing input | Competes with litter consumers and changes where minerals return | Ecological recovery phase |
| Stone | Excavated terrain; durable alternative construction | Changes geometry, access and potentially water flow; gameplay item quantities need an explicit yield model | Digging phase |

Begin with four item definitions—fruit, structural biomaterial, ration, building component—and water as a volume stock. A recipe states input amounts, work, output and residue. Keep an explicit conversion between game units and ecological stocks; count organic matter and mineral companions without inventing a full chemistry system. Energy has legitimate dissipation and named inputs; it is not conserved as usable food energy forever.

Avoid two easy ways to invalidate the hook. First, “remove plant, then add wood” can double-book material if removal already returns the plant to the ground. Harvest must split the stock once. Second, eating cannot simply erase all of a ration's ecological material. Record the simplified metabolic return, waste or explicit export. Stored and installed material remains withdrawn from the living cycle until recovered or returned.

For a stock audit, compare **world + loose items + carried items + stores + construction + colonist stocks + waste**, with named external inputs/outputs. Reconcile according to each stock's real conversion rules. A total that closes is necessary, but does not prove that the right patch, species or consumer received it.

### Other units: roles first, alien forms second

Existing wildlife is already the most valuable “other unit” content. Add a new organism only when a missing role explains a measured imbalance. If litter accumulates, first check whether littershredders can reach it and reproduce. If fungal biomass accumulates, inspect fungal consumers and their diet. If prey expand without check, examine the predators' access, prey choice and recruitment. If fruit is unused, ask whether its present consumers can reach it before inventing another eater. These are questions from the [roles triage](../ecology-roles-2026-10-09.md), not claims that its October 9 numbers remain current.

Later candidates, if play reveals a need: a transport role expressed as an alien mobile symbiotic body whose cargo capacity competes with its own feeding/rest; a recovery role expressed as a sessile detritus processor that returns nutrients locally while requiring a viable habitat. These are role sketches, not selected species, visual designs or proposed free logistics. A machine carrier is a separate alternative. Ordinary colonists should handle hauling, surveying and tending before any specialist is built.

Behaviour follows opportunity and bodily needs. No animal receives rewards for movement, bites or “balancing” the world. Every new ecological quantity gets a named serde field, unit/meaning and registry row. Regulation comes from actual consumers and resource limits, not default population caps. [Working policy](../../WORKING_POLICY.md), “Balance through roles,” “Shape the situation” and “Every number is a knob.”

### A small technology graph

Use a graph of roughly six to eight capabilities, introduced after the basic loop works. Basic food, drinking and shelter must be available before research. A discovery can reveal a project; research consumes colonist time and a finite sample or material budget. It unlocks a method, not free resources or universal productivity.

| Branch | Example dependency and unlock | New decision |
| --- | --- | --- |
| Storage | Basic processing → preservation/storage improvement | Spend material and labour to buffer shortages rather than expand harvesting |
| Material use | Basic processing → dead-wood recipe or reclaimed components | Use a different ecological stock; weigh decomposer habitat against living producers |
| Recovery | Observe a depleted patch → nursery/soil-return method | Reserve biomass, seeds and labour now for possible later supply |
| Water, optional | Storage + surveying → controlled intake → powered lift | Move water uphill or buffer drought, paying energy/work and reducing supply elsewhere |

Dependencies should be visible before spending. Offer alternative input recipes only when they have different supply consequences. Preserve research completion and partial progress in saves. Do not award an unlimited science currency for births, kills, repeated planting or ecological damage followed by repair. Factorio's concrete-trigger precedent is useful here; its full production complexity is unnecessary. [Research design](https://www.factorio.com/blog/post/fff-376).

From the [older game roadmap](../game-roadmap-2026-09-16.md), reuse meaningful capability branches, explicit world commands, paid devices, observation and separation of visual lighting from simulation time. Do not automatically import genome points, player-directed breeding, a barren start or learned creatures. Those serve the ecology-builder/evolution path and would create a second progression game before colonist survival works.

## 5. Phases to a playable prototype

These are proposed slices, not permission to implement or a demand to finish all scale optimisations first. Each should leave something playable. A small-map version can be useful before the larger-map destination is achieved, but should be labelled honestly.

### P0 — three colonists take something the world needs · L

**Build:** one authored starting scenario on an existing terrarium-size map, three colonists, hunger/thirst/rest, harvest/haul/prepare/build jobs, a store, a hand-work station and simple shelter. Use the four item definitions above. Show task, inventory, blocked reason and the selected patch's supply. Save/load the whole new game state from this first slice.

**Temporary simplifications:** approved interim colonist/building representations; one body profile; a fixed initial supply grant recorded as an input; one construction footprint; no research, power grid, migration, combat or general terraforming. The present camera is acceptable for this small mechanical experiment. Shelter can initially supply a rest benefit without a temperature model. These simplifications must be named in the prototype.

**Do not fake:** stock depletion, wildlife competition, carrying, interrupted-work accounting or the effect of removing a producer. Pick a food patch whose existing consumer and refill behaviour can actually demonstrate the loop; confirm this from a saved start before building more content.

**Player exit:** without console commands, a player feeds the group and completes a shelter, notices that aggressive harvesting has made the local supply worse, and restores access to food by reducing pressure or using another patch. Reloading during a haul neither duplicates nor loses the load. If this is only a pleasant building scene with no understandable consequence, revise the scenario before P1.

**Dependencies and scale:** existing session/ecology/save seams; a small colonist route adapter. No dependency on 512², the groundcover rollout or the complete route hierarchy. Measure the small scene at the actual simulation fidelity, including harvest and saves. Current-scale 1× simulation and usable UI must remain possible with the added jobs; proposed responsiveness targets are below.

### P1 — a settlement can sustain ordinary work · L

**Build:** several building footprints, placement validity, construction/deconstruction, stockpile filters, repeat orders with a stock target, and more robust job priorities. Add simple digging as paid work, with reachable work faces and refusal where the prototype cannot handle support or access. Admit a small increase toward 6–12 colonists through an explicit arrival rather than a full birth system.

**Player exit:** the player lays out a short production chain and leaves it working while inspecting elsewhere. A blocked path, full store or exhausted input explains itself; cancellation and moving priorities recover the chain. The settlement's layout changes delivery time enough to influence a choice.

**Dependencies and scale:** P0 transfers/jobs; route invalidation from S3–S5 as available, plus colonist-specific replanning. Exercise repeated digging and several simultaneous jobs on terrarium and wide maps. Route patch time alone is insufficient: measure the complete edit through occupancy, water reads, rendering and next usable path. No continuing simulation-wide pause per shovel action is acceptable as the intended interaction.

### P2 — make ecological damage and recovery the reason to plan · L

**Build:** a second supply strategy using a different stock, one deliberate recovery action, and a clear disturbance such as a dry period. Start recovery with reserving/rotating harvest areas and a paid replanting or soil-return action; show whether its required seeds, water and nutrients are available. Add simple danger alerts and retreat if wildlife contact is part of the chosen scenario.

**Player exit:** two plausible strategies can feed the settlement through the disturbance, with different material, labour and habitat costs. Overharvesting makes a specific dependency fail; the player can explain why and intervene before total failure. Restoration does not instantly reset the ecosystem, and preserved habitat has a practical value beyond a score.

**Dependencies and scale:** P1; measured readiness of the ecology used by the scenario; groundcover consumers only if the scenario uses field harvesting. Branch moderate harvest, heavy harvest and no-harvest from the same saved starts to separate player effects from spontaneous ecological decline. Profiles include the stressed/recovering state, not only the quiet opening. Turning the camera away must not alter any ecological outcome.

### P3 — the intended larger landscape and perspective view · XL

**Build:** a finite 512×512 horizontal world, useful separated habitats and travel, and a movable perspective camera in the Rust renderer within Godot. Introduce storage/publication locality where measurements require it; finish local edit dependencies and consider S8 hierarchical routing for long journeys. Use connected support regions: a cave floor and a surface above it cannot share food or a route just because they share a horizontal chunk.

**Player exit:** the player moves freely between the settlement and a distant resource patch, starts an outlying work site, edits a route and saves without a recurring long freeze. Activity continues in the unseen settlement and habitat. Large-map travel creates an actual logistics decision rather than merely extending idle walking.

**Dependencies and scale:** P1 supplies the relevant edit/logistics workload; P2 identifies which ecological distinctions must survive. Prototype perspective early enough to expose art and picking problems, but do not hold P0 for it. At 0.125 m, 512² is 64×64 m; with 128 vertical cells it contains 33.6 million voxels. It is about 4.27× the footprint/volume of 640×128×96, not an unlimited world. Report physical dimensions and colonist body scale as well as cell count. [Scale review, judgment and §2](astra-scalability-2026-10-18.md).

**Required evidence:** current-fidelity timing at representative wildlife/vegetation density, ordinary and repeated-edit latency, frame latency/publication age, RSS/VRAM, founding/load time and save peak memory. A sparse empty map passing is insufficient. First profile actual bottlenecks; do not require a generic far-field ecology rewrite if ordinary locality suffices. Keep individual animals first. A 1024² experiment is a stretch after this phase, with another fourfold area/volume increase at fixed height; it is not a prototype completion condition.

### P4 — progression gives the player a reason to choose · M

**Build:** the small technology graph, a research work order and visible prerequisites/costs. Add only the recipes/buildings needed to make its branches real. Optional local terraforming is a separate **L** addition here: one intake/storage/channel or pump chain, with a limited power/work model and visible downstream effect.

**Player exit:** after the same opening, the player can pursue two different solutions to the next scarcity. At least one unlock changes which stock or place can sustain the settlement. Choosing the other branch remains playable. If the optimum is always “research everything as quickly as possible,” reduce the catalogue or strengthen the resource/time tradeoff.

**Dependencies and scale:** P2's proven choices; P1 production. This can be designed and tried on the smaller map before P3 finishes. Device edits, water demand and sustained production join the 512² workload before claiming the large-map prototype complete. A pump must not rely on camera-dependent water updates. Regional catchments are required only if the selected scenario depends on local groundwater drawdown.

### P5 — a complete, repeatable prototype session · M–L

**Build:** a compact introduction, usable alerts and help, one scenario with alternative layouts/seeds, and a clear session goal such as carrying the settlement through a resource-poor period while keeping a working local supply. Allow continued play afterward. Show loss and restart clearly; no campaign or metaprogression is needed. Refine colonist identity through a few consequential traits only if the basic work is legible.

**Player exit:** someone who has not read these documents can start, build, understand a problem, choose a response, save and resume. They can identify both the useful extraction and its ecological cost. A failed attempt teaches a choice they want to try differently. This is the test of the prototype, not a claim of long-term retention or a finished commercial game.

**Dependencies and scale:** P0–P4's chosen scope, including P3 for the requested large-map/perspective destination. Verify the representative end-of-session world as well as the start. Slow founding, peak memory, save/load, stale selections and late job backlogs count as performance problems. Ship no nominal speed option the measured hardware cannot sustain. The ambient display remains separately usable without colony UI.

**Optional VR branch · XL:** after a perspective rendering spike, test one headset/platform and the frame handoff before designing immersive interaction. A read-only ambient view could come before VR building controls. VR does not unblock colonists, production or ecological gameplay and should not sit on their critical path.

## 6. Scale and validation without building a research programme first

The ledger's late wide-world measurement is 27.9 ms/tick, with 23.0 ms fauna, including 18.2 ms sensing, and an overlapped water leg of 11.1 ms. These are a recorded workload, not today's benchmark or additive phase budgets. Its S3 branch result is about 51 ms for a terrarium route patch versus 212 ms whole rebuild; changed lineage exports/components still do global work. Neither figure establishes end-to-end editing or 512² performance. [Scale ledger](../../.claude/ledgers/scale.md).

Proposed initial experience budgets, to agree against one named desktop/profile: sustain 20 simulation ticks per second at 1×; aim for normal tick p95 within the 50 ms tick interval, visible command feedback within 100 ms, and at least 30 rendered frames per second while moving the camera. Record p99/worst tick and frame/command latency too: an acceptable mean can hide a one-second freeze. A queued job may take minutes of simulated labour; acknowledging it should not. These are planning targets, not current results, canonical limits or assertions to pin in tests.

For every phase, record population/plant density, water activity, dimensions, hardware, thread allocation and whether the sample includes edits and saving. Advertise fast-forward only at achieved throughput; it executes more fixed steps, not a larger physics step. Do not import training-water approximations into the playable display by accident. Keep organism graphics at today's resolution if a coarser simulation becomes useful.

The most useful architectural preparation is modest: authoritative resource ownership; stable IDs; commands committed on the simulation side; and save/publication boundaries that can eventually work per chunk. Storage chunks, ecological patches and render chunks have different jobs. A remote active hunt still needs simulation; a quiet visible water column may be eligible to sleep. [Scalability architecture, §2](astra-scalability-2026-10-18.md).

When implementation begins, use tiny mechanism checks for reservation release, competing withdrawals, conservation, route changes and save/load during work. Use bounded labd scenario studies for slower ecological questions; inspect the initial state, then a short segment with moving/eating animals and the intended harvest mechanism firing. Only extend when the unanswered question needs it. For slow clocks, branch a suitable saved world. No full workspace suite or study is needed for this document. [Working policy](../../WORKING_POLICY.md); [labd](../lab-daemon.md).

Add tools that answer actual decisions: why is this worker idle, who reserved this load, where did this material go, why did this plant stop growing, and how much time is spent walking? Keep developer timings and stock audits in explicit tools. The game can expose a selected object's useful explanation without putting a diagnostic dashboard over the ambient world. Labd can compare scenarios and ecological stocks; it cannot measure whether a choice is interesting without someone playing.

## 7. Questions for Wrysk, in blocking order

Bring these one at a time. Recommendations below are provisional assumptions for the roadmap; no answer is recorded on Wrysk's behalf.

1. **Whose lives should the player care about?** Options: **A**, a few named colonists; **B**, a larger settlement managed through labour and services; **C**, mostly machines tending an ecosystem. **Recommend A**, beginning with three and growing toward 6–12. It determines bodies, needs, jobs, UI and scale priorities. B is a valid different game, closer to the management emphasis of Songs of Syx.

2. **What are colonists relative to this world?** Options: **A**, native alien people using local food and materials; **B**, visitors needing processing or protected habitats; **C**, artificial workers whose needs are energy and maintenance. **Recommend A for the first prototype**, with biology and appearance left for Wrysk. It gives the shortest route to competition for existing ecological stocks. B makes food compatibility and life support a substantial new dependency.

3. **What is the first complete experience?** Options: **A**, establish a small settlement and get through one scarcity; **B**, an open-ended settlement sandbox from the start; **C**, restore a damaged place with a supporting settlement. **Recommend A**, with continue-playing afterward. It provides a finite test of the hook without making endless survival or planetary restoration prerequisites.

4. **How large and how physically scaled?** Options: **A**, small first slice, then a 512² footprint at current terrain scale; **B**, a substantially larger physical landscape using coarser simulation; **C**, several separate local maps. **Recommend A**, while choosing colonist body size and building footprints early. A 64 m square is not automatically large for its inhabitants; B may become necessary, but deserves an explicit physical scale rather than a voxel-count promise.

5. **How much terraforming belongs in the first complete prototype?** Options: **A**, harvesting/building with limited digging; **B**, local water and habitat engineering; **C**, planetary habitability transformation. **Recommend B as an optional addition after P2**, provided the core extraction loop is already enjoyable. A is the smaller finish; C is a different scope.

6. **How should technology become available?** Options: **A**, discoveries plus material/labour-funded research branches; **B**, a conventional research-point tree; **C**, drafted blueprints and constrained runs. **Recommend A**, with six to eight capabilities. It makes research depend on the world without requiring either evolution currency or random access to essential food production.

7. **How severe should ecological mistakes be?** Options: **A**, readable local damage with costly recovery; **B**, frequent irreversible losses and harsh survival; **C**, largely relaxed building with forgiving resources. **Recommend A**. Allow genuine exhaustion and eventual failure, but make the first consequence diagnosable before a whole session collapses. Avoid an invisible global “you harvested too much” trigger.

8. **How directly does the player control work?** Options: **A**, designations/priorities with emergency direct orders; **B**, frequent individual orders; **C**, broad production quotas with little individual control. **Recommend A** for named colonists. It supports watching the world while preserving intervention when a route or danger matters.

9. **What happens when the player stops attending?** Options: **A**, pause on close and deliberate quiet observation while open; **B**, keep the colony running unattended; **C**, simulate bounded offline catch-up. **Recommend A for the prototype**. It keeps the ambient heritage without committing colonist survival to an absence policy before the economy is understandable.

10. **Where does VR sit?** Options: **A**, desktop perspective first; **B**, desktop plus an early read-only headset experiment; **C**, VR interaction as the primary game. **Recommend A**, or B if the ambient VR possibility is itself the main curiosity. C changes presentation and control requirements enough to warrant a different first slice.

## 8. Risks and deliberate exclusions

| Risk | What would reveal it | Response |
| --- | --- | --- |
| Ecology is impressive but irrelevant to survival | Any patch or recipe works equally well; extra harvesting has no meaningful cost | Choose a contested, locally finite stock and a reachable alternative; prove one consequence before adding content |
| The ecosystem declines without player pressure | No-harvest starts fail similarly to harvested ones | Separate baseline failure from intervention; repair missing roles/access before tuning the player into an accidental caretaker of a broken baseline |
| Consequences arrive too late | The interesting outcome needs hours of unattended waiting | Use immediate stock depletion, mature starting habitats and measured fast-forward; discuss game-specific pacing rather than script outcomes |
| Preservation is always best, so building feels wrong | Every useful action merely destroys value | Give settlement benefits real value; recovery, substitution and spatial expansion should trade labour/material/time, not moral points |
| Recovery is free or stockpiling defeats the game | Infinite safe leftovers, perfect recycling, or unlimited biomass locked in storage | Keep finite carrying/storage, labour and material sinks/returns. Add spoilage only if needed; dead wood and waste already support other roles |
| Worker failures masquerade as resource problems | Idle workers, duplicate claims, inaccessible targets, permanent retries | Show the blocked reason; handle reservation release, stale targets and changing access as core job behaviour |
| Graph locality is mistaken for complete edit locality | Small digs still freeze publication, occupancy or water bookkeeping | Use the [sibling invalidation list](../pathfinding-plan-2026-10-18.md), §10, and measure command-to-visible-result latency |
| Representation changes remove the hook | Equal world totals but implausible local feeding, water access or recolonisation | Preserve connected habitats and local stock transfers; compare local disturbance response, not only global balances |
| The camera expansion changes the established look | Organisms become unreadable or terrain exposes unwanted geometry | Treat perspective as an early renderer/art review with Wrysk; preserve the art direction and D-0005 split |
| Large-map boot/save peaks dominate | The map fits while running but freezes or exhausts memory at founding or save | Budget those operations separately; coherent chunk snapshots and constructive founding are candidates, not assumed completed work |
| References turn into a content shopping list | Work expands into politics, combat, factories and planetary simulation before harvesting is fun | Hold the prototype to its causal loop and finite session; each new subsystem must solve an observed play problem |

Do not build for this prototype: learned colonist or animal brains; a full social/anatomical simulator; a large cast of recruitable species; factions, trade diplomacy or raider armies; belts and combinators; a comprehensive power/gas/temperature simulation; planetary atmosphere chemistry; infinite streaming worlds; animal cohort approximation merely because the camera moved; multiplayer; a campaign/metaprogression layer; or a modding platform.

Also defer automatic save migration across structural development changes, elaborate archival systems and a general-purpose quest/event framework. Follow the repository's existing disposable-world/schema policy while making ordinary saves of the current prototype complete. The first implementation package should be P0's harvest-to-haul-to-build loop with one honest ecological consequence, not a tech-tree editor or a catalogue of future units.

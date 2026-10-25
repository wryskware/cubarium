---
design_status: exploration
last_reviewed: 2026-10-22
---

# Astra — how the colony hears you

Independent ideation for Wrysk. Six alternative foundations, not six features to stack together. My preference is **Undertakings**, supported by **Provisioning** and a small amount of **Survey Fleet**. The interesting change is what an order means, not the shape of the cursor.

The current brief supplies the world and constraints. Context checked: [orders handoff](../handoffs/colony-orders-2026-10-22.md), [P1 plan §§2.3 and 2.7](../colony-p1-plan-2026-10-21.md), [roadmap §8](../colony-sim-roadmap-2026-10-19.md), and the canon ledger. The existing designation, assignment and blocked-reason machinery is a starting point; everything proposed below is new unless the brief already supplies it. An AI brought by the settlers is a useful optional fiction. It need not know that the Core exists. Appearance remains Wrysk's call; world objects below describe functions, not styling.

## 1. Survey Fleet — orders become evidence left in a place

**Fiction and action.** You are the expedition's survey AI. Your drones can inspect and mark; colonists do the heavy work. With a mouse, touch a tree, rock face or animal, choose the relevant task, then sweep additional targets into the instruction. With a gamepad, aim a ground cursor, tap to anchor a selection, and sweep with the stick while holding a trigger; bumpers adjust reach. Both offer single-target snapping and subtraction. A forest uses a stroke through its interior plus a bounded spread across matching trees. A tunnel uses a mouth, a chosen section and a chain of waypoints. Neither requires drawing every voxel.

**In the world.** Drones fly out, attach or place markers, and return reports. A tree gets a work mark, a tunnel gets survey stakes, and a hunt gets a last-seen trail rather than a magical tag that follows prey through rock. The draft appears immediately to the player; dispatched, surveyed and accepted are separate facts. A drone encountering a flooded entrance brings back that observation. For ordinary work within the settlement, transmission can authorize work immediately and drones merely establish durable site references. Remote work can genuinely depend on survey completion.

**Colonist response.** Workers seek valid marked opportunities through the ordinary job system. A mark grants permission, not immunity to hunger or fear. A shy worker may abandon the clearing after seeing a Veilhound while another continues at its nearer edge. The site reports “work stopped after predator sighting”; the individual names what interrupted them. A drone failing to reach the site is a delivery failure, not colonist disobedience. A vanished prey animal means “lost contact,” not “hunt refused.”

**Scale and big work.** Store one instruction per site with a bounded target set, not a drone mission per tree. Drones mark boundaries and entrances; workers propagate work within those limits. At 100 colonists the player manages a few sites and checks exceptions. Tunnel authorization advances with the exposed face, so a survey drone never has to fly through solid rock. Cancelling the instruction revokes work immediately; retrieving physical markers is cosmetic housekeeping.

**New sim needs.** Drone bodies and routes if travel matters; instruction delivery state; durable site references; observed rather than omniscient hunt locations; bounded selection rules; advancing dig fronts. Local marks can initially reuse designations. Drone battery, repair and production are optional additions, not prerequisites for the fiction.

**Main risk.** This can remain a familiar toolbar with an expensive delivery animation. It earns its existence when surveying changes what you know, or when a lasting mark lets a crew continue without your attention. It does not earn its existence by making every click wait.

**Borrowing.** *Death Stranding*: leaving useful directions and warnings in the world for someone else to act on, as described in its [sign system](https://www.playstation.com/en-us/games/death-stranding-2-on-the-beach/death-stranding-2-on-the-beach-guide/). Here the recipients are simulated colonists, and marks authorize bounded work rather than confer bonuses.

## 2. Undertakings — give a purpose and limits, let people choose the work

**Fiction and action.** You are the colony's planning intelligence, entrusted with proposals that people can act on. Start from a place or need: “make this hollow habitable,” “bring meat to this store,” “connect these two entrances.” Mouse users click the subject and choose an outcome, then place spatial limits. Gamepad users focus the subject, choose from a short action wheel, and place anchors with confirm; the D-pad adjusts quantities or width. A brief plain-language readback states the goal, permitted sources and stopping condition. No free-text parser is needed.

**In the world.** An undertaking acquires a meeting point and a worksite: a shelter footprint, delivery destination, or surveyed tunnel alignment. Colonists arrive with supplies, work spreads from accessible edges, and completed sections remain useful before the whole undertaking finishes. Selecting the site reveals the current bottleneck and what workers have actually accomplished. The intended result has a world location, even when the necessary labour is scattered.

**Colonist response.** The undertaking exposes several useful jobs. “Supply this camp with meat” can create hunting, butchering and hauling opportunities, depending on what exists. Bodies choose feasible opportunities under their needs and temperament; nobody must wait for an appointed foreman. A worker can switch from digging to clearing spoil because the face has become inaccessible. They cannot silently expand a felling boundary or hunt a species the player excluded. Deviation concerns means; changing the promised outcome requires another player choice.

Refusal should produce a concrete renegotiation: “The marked route has standing water; work is suspended here.” The player can drain it, change the route or withdraw. Fear is “the available hunters retreated,” not an invented personality veto. Worker reports may be incomplete, but the job system must still explain its actual blocker. Do not ask the player to approve every sensible substitution inside the original limits.

**Scale and big work.** A forest clearance is one undertaking with a fixed boundary and disposal destination. A long tunnel is one undertaking with an alignment, section and successive accessible faces. At 100 colonists, the meaningful choice is which undertakings receive limited material and working space. Additional workers help only where there are useful tasks; they do not all claim the same face. Stop replenishment at the chosen delivered quantity; indefinite harvesting requires an explicit standing undertaking.

**New sim needs.** Persistent outcomes, source permissions, stopping conditions, dependency templates, project-level material reservations, and local job generation. This is more than a new front end for nearest-job assignment. Use a small library of understandable plans, not a general planner that promises anything the player can phrase.

**Main risk.** The planner can become the real player, leaving Wrysk to approve a queue of solved problems. Keep location, sacrifices and boundaries in the player's hands. “Survive the dry season” is too broad; “fill this store from these permitted grounds” leaves the ecological decisions intact.

**Borrowing.** *Star Trek: The Next Generation*: the captain gives an away team an objective and constraints, and the team reports obstacles rather than requesting instructions for each footstep. Borrow that relationship, not its command hierarchy or technological omnipotence.

## 3. Provisioning — tell people what matters by making it possible

**Fiction and action.** You are a caretaker AI with authority over communal equipment and infrastructure. Your strongest orders are arrangements: put a butcher station near the hunting ground, establish a spoil destination, open a route, send supplies. With a mouse, select an existing store or kit, choose a destination and the amount to transfer. With a gamepad, focus the source, choose “send supplies,” snap to a destination and adjust the amount. These are haul requests carried out by colonists, never teleportation. A new camp starts with a placed facility footprint and an initial delivery.

**In the world.** Supplies accumulate, paths shorten, temporary shelters appear and a camp becomes viable. Workers spend more time there because their useful work is now less costly. Removing an unnecessary detour may attract labour more effectively than increasing a priority. A camp's accepted inputs and intended output are inspectable, so the player knows what opportunity they created.

**Colonist response.** Workers evaluate actual travel, available materials, access to food and rest, and whether their output has somewhere to go. Temperament changes how an individual weighs exposure or company; it does not supply an arbitrary work bonus. A nearby camp may make a shy colonist willing to work at a forest edge without making the forest safe. If a camp remains unused, inspect actual failed attempts or current constraints: “no reachable meat supply,” “delivery route interrupted,” “no usable work face.” Moving a flag alone changes nothing.

There must still be explicit authorization for irreversible changes. A camp is not permission to flatten its surroundings. A few placed boundary anchors define which grove can supply timber; a tunnel entrance and endpoint define the excavation. This concept changes how labour is drawn to an authorized job, not whether consent to destroy things is needed.

**Scale and big work.** At 100 colonists the player arranges several working settlements within the asteroid. Forest clearance advances when haul capacity and rest access support it. A tunnel grows from a supplied mouth; moving the spoil drop or adding access can unlock more work. At the smallest scale, one destination and an ordinary designation suffice. No one should need a new camp to move a fallen branch beside home.

**New sim needs.** Camp service relationships; supply requests and reservations; job choice that accounts for work cost and destination capacity; temporary facilities if desired. The initial version can use existing stores and shelters. Tools, fatigue costs or fuel only influence choices once those things actually exist in the sim.

**Main risk.** This may become a wonderfully immersive logistics game that cannot express a precise desire. It also risks a starvation exploit if starving people is the easiest way to redirect labour. Keep baseline food access communal; withdraw project equipment or capacity, not people's right to eat. Preserve a small explicit site-authoring tool.

**Borrowing.** *Death Stranding*: infrastructure makes previously arduous travel practical, and changes later behaviour by changing the journey's cost ([official tips](https://blog.playstation.com/2019/11/07/hit-the-ground-running-with-these-day-one-death-stranding-tips/)). The appeal is watching people use an opportunity you built.

## 4. Precedents — teach the colony what you mean by “like this”

**Fiction and action.** You are the colony's shared procedural memory. Instead of issuing the same order repeatedly, select a successful piece of work and propose it as a local practice. A mouse user selects a completed clearing, delivery or tunnel section, then chooses “use this example here.” A gamepad user cycles nearby completed work, confirms the example and snaps to a destination. Both then confirm a short generalization: “extend this tunnel section along this alignment,” or “take fallen wood from this grove to this store.” One example alone never silently becomes a universal rule.

**In the world.** A demonstration site remains available for inspection. New work resembles the example: the same passage section extends, the same local collection routine recurs. A colonist may demonstrate it to newcomers at a workbench or site. That encounter is a possible later fiction, not a requirement to walk every new worker through a tutorial. The player's lasting artifact is a practice with an explicit scope and end condition.

**Colonist response.** A precedent makes useful work discoverable; it is not a recorded movement script. Workers still choose routes, interrupt for needs and avoid threats. If the example assumes exposed dry rock and the next face is flooded, they stop and report which assumption failed. “This part differs from the example” should identify the difference, not demand that the player guess what a learning model inferred. Restless colonists may leave a repetitive job sooner; patient ones may persist, without being permanently assigned occupations.

**Scale and big work.** A few shared practices can serve 100 colonists without programming 100 bodies. For a forest, demonstrate what counts as eligible material and set a bounded grove; the practice finds matching opportunities there. For a tunnel, use a section and route, advancing only from accessible faces. Exceptional trees, wet rock or an unexpected organism interrupt the relevant portion rather than invalidate all work. Studying a species can reveal a new valid practice, linking progress to knowledge rather than to a larger menu of unexplained verbs.

**New sim needs.** Work examples, explicit generalization templates, applicability checks, shared practice records, versioning and a way to retire a practice. No machine learning is necessary. Routine permissions must expire or stop at their stated limits; cancellation prevents future jobs but does not undo completed physical work.

**Main risk.** This is the concept most likely to betray “shape situations, don't script behaviour.” Teaching should describe acceptable transformations under conditions, not dictate sequences or reward obedience. If players must debug worker programs, the design has crossed into another game. It also needs a direct first-use instruction before any example exists.

**Borrowing.** *Autonauts*: showing an action to teach repeatable work, documented by [its developer](https://denki.itch.io/autonauts). Borrow demonstration as an input gesture; leave behind the expectation that living colonists execute programs like workerbots.

## 5. Expeditions — orders are departures, commitments and returns

**Fiction and action.** You are the expedition's dispatcher. The unit of intention is an outing: gather here, carry these supplies, attempt this work, return under these conditions. With a mouse, place a rendezvous, connect a few route waypoints and choose the objective. On a gamepad, place the rendezvous under the cursor, add waypoints with taps, then choose the objective and return condition from discrete choices. Release the expedition when ready, or authorize departure once its stated minimum is met. Recall is always one action on the expedition.

**In the world.** Colonists gather, supplies arrive, the party leaves, and survivors come home with goods and observations. The gathering is useful information: three people waiting beside an empty supply drop tells a different story from a party already beyond the ridge. A remote worksite becomes a destination people visit together, rather than a cloud of independent claims.

**Colonist response.** People join when they can meet the outing's requirements. A social colonist may prefer company; a loner may choose a separate haul. A shy hunter may join a group while refusing the same exposed route alone, but numbers must only confer protection supported by actual behaviour and combat. Once away, hunger, predators and obstructed routes can break up the party. Reports distinguish “waiting for supplies,” “two members turned back after a sighting,” and “remaining workers returned with the haul.” No magical formation keeps a fleeing body attached to the group.

The player specifies a destination and permitted work, not a fixed choreography. An expedition that loses access can return with a useful report rather than stand forever. Recall asks people to return by feasible routes; it does not cancel their survival responses or instantly teleport them home.

**Scale and big work.** At 100 colonists, expeditions become recurring shifts with a few concurrent destinations. Forest work proceeds through outings from a camp; a tunnel uses recurring supply and excavation parties. Their stopping condition can be a carried quantity or the end of a work period, with safe return taking precedence. Routine chores near home remain standing work: making every meal or haul a departure ceremony would be intolerable.

**New sim needs.** Party membership, rendezvous readiness, shared route intent, supplies, return conditions, partial departures and explicit handling of leader loss. A party can share an objective without requiring a leader body. Assembly deadlines and minimum readiness need clear fallback behaviour so one sleeping member cannot lock everyone else in place.

**Main risk.** It can turn an ambient colony into a squad tactics game. It also risks replacing rectangle drags with waypoint drudgery. Use remembered routes, automatic sensible travel between a few anchors, and reserve detailed route shaping for genuinely meaningful alternatives.

**Borrowing.** *Pikmin 4*: gathering a dispersed workforce and bringing it home is itself a meaningful action ([Nintendo's description](https://www.nintendo.com/us/store/products/pikmin-4-switch/)). Borrow departure and recall, not throwable workers, instant obedience or a mandatory embodied camera.

## 6. Petitions — the colony proposes; you decide what it can undertake

**Fiction and action.** You are a communal planning institution embodied in an AI. Colonists notice problems and bring proposals grounded in experience: a hunter wants a closer butcher site, diggers want a different entrance, sleepers want another shelter. Your power is to authorize shared resources, settle conflicts and ask for alternatives. Mouse users select the petition's origin in the world, inspect its suggested site, then accept, amend or decline. Gamepad users cycle pending proposals, jump to their locations and choose the response; amendments use snapped site anchors. Players can also select a place and request a proposal, so they are never hostage to random petition arrivals.

**In the world.** Someone scouts an alternative, stakes a proposed footprint, or points out the route they keep abandoning. Approved proposals acquire supplies and become worksites. Rival proposals can occupy the same scarce patch: a safer sheltered path may consume a grove another group uses. This is a conversation conducted partly through physical plans, rather than a sequence of portraits interrupting the game.

**Colonist response.** A proposal originates from a witnessed constraint and recruits people for whom it is useful. Approval commits communal materials; it does not compel its author to work while hungry or afraid. Workers can withdraw when conditions invalidate the proposal. “The hunters' proposed crossing is now flooded” is legible. “The proposer died; three others still want the crossing” lets the project outlive its author. Later social conflict could produce principled refusals, but the three existing temperament traits do not by themselves simulate ideology, loyalty or consent.

**Scale and big work.** Aggregate repeated experiences into one proposal with named supporters and dissenters, not 100 individual notices. A large clearance or long tunnel is a proposal whose scope the player can amend before authorizing the irreversible work. Once approved it generates ordinary work without a vote for every tree or voxel. Colonists should offer different feasible locations or extents, not ask the player the same yes/no question forever. Routine ongoing work needs no repeated approval.

**New sim needs.** Observed problem records, a bounded library of candidate responses, supporters, commitments, competing resource claims and reasons for withdrawal. A later social layer would need beliefs and relationships beyond temperament. The first experiment could generate three proposal types directly from repeated real blockers, with no procedural dialogue or broad political simulation.

**Main risk.** The player may become a complaints clerk who only reacts. Worse, attractive prose can disguise an arbitrary event deck. Every petition should point to a real site and an actual experience. Requests for alternatives preserve initiative, but this remains a deliberate shift away from freely sketching a colony into existence.

**Borrowing.** *The Dispossessed*: communal work allocation and the friction between personal judgement and collective obligation. Borrow the social question, not a claim that voluntary institutions automatically produce harmonious labour. *Majesty*: agents retain their own motivations while the player changes what the settlement supports; its [manual](https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/25990/manuals/Majesty_Manual_HD.pdf) describes indirect influence through rewards. Here concrete resources and negotiated projects replace cash bounties.

## My ranking and what I would combine

1. **Undertakings.** Best foundation. It changes the player's sentence from “perform this verb on these objects” to “achieve this result within these limits.” It scales naturally and lets discoveries create new kinds of work. Its success depends on leaving meaningful choices outside the planner.
2. **Provisioning.** Best expression of Cubarium's own principle. A camp works because you changed the situation. I rank it below Undertakings because supplies alone cannot specify a desired tunnel or protect a particular grove from clearance.
3. **Survey Fleet.** Best immediate experiment and strongest development of Wrysk's seed. Very easy to understand, with a plausible route from existing designations. Its ceiling is lower if drones do nothing except animate approval.
4. **Expeditions.** Best emotional rhythm: waiting, departure, apprehension, return. Especially promising for dangerous hunts and first contact with deep places. Less suitable as the universal interface for everyday labour.
5. **Precedents.** Most interesting long-term relation to study and collective knowledge. Also most likely to become programming homework or hide destructive generalizations. Prototype one narrow use before building a teaching system.
6. **Petitions.** Strongest later route into society, weakest first foundation. It needs colonists whose observations and competing interests already feel credible. Bringing it forward would make an interface experiment carry an entire social simulation.

My preferred combination is **Undertakings for intent, Provisioning for feasibility, Survey Fleet for exact spatial expression**. Example: request a passage to a known cavern; choose its surveyed alignment and limits; establish the mouth's supplies and spoil destination; watch work advance until water or another concrete obstacle changes the situation. Drones make the agreement tangible. They need not schedule every worker.

I would add **Expeditions only at the frontier**, where going together and returning matter. Much later, a petition could propose an undertaking and a precedent could simplify its recurring work. Neither belongs in the first combined prototype.

To feel the difference cheaply, try one forest site and one tunnel with the existing jobs, a site-level goal and an explicit stopping condition. Let the player alter the destination store and see whether work responds for an understandable reason. The decisive question is whether changing the situation feels like giving an order. A fleet economy and generated conversations can wait.

## Traps in the seed ideas, and ways around them

**An AI is a role, not an explanation for every failure.** “They disobeyed the AI” erases important distinctions. Undelivered, impossible, interrupted and deliberately refused are different states. Derive the explanation from what actually happened. Early refusal can simply be a living body choosing food, rest or escape; ideological resistance needs a later social model. A low-level job report is allowed even when its presentation has an in-world voice.

**Being an AI can spoil the Core.** If the player is already the asteroid's machine intelligence, ignorance of the machinery holding its air becomes awkward. Start as a settler-built or settler-carried system with ordinary observations. Discovering the Core can then be an encounter with another machine, potentially one whose priorities conflict with the colony's. Keep that encounter a possibility, not a lore decision made by this document.

**Drone latency must buy something.** Watching one departure can be delightful; watching the hundredth before a tree becomes actionable is a tax. Acknowledge commands immediately, let the camera leave, and batch site visits. Physical travel should gate new information or genuinely remote access, not every routine instruction. Cancellation and emergency recall must not wait for a drone delivery. If limited communications ever matter, the exception must be explicit rather than an accidental consequence of an animation.

**Painting replaces one geometric problem with several others.** A broad stroke can select the canopy while missing the ground, hit the wrong cave level, or keep adding replacement plants forever. Separate target selection from work duration. Show the exact target set before acceptance; make ongoing selection an explicit choice. Use surface locking, single-object snapping and an explicit depth or section for excavation. Tunnels deserve a section swept along a path. Large groves deserve bounded expansion from a seed stroke. One universal brush is the wrong ambition.

**A gamepad should author intent, not imitate a mouse.** Use anchors, object cycling, connected selections and adjustable extents; keep fine painting as an option. Preview and undo should be equally available on both devices. Test the same awkward case on each: a narrow tunnel beside a protected pocket, or a useful grove beside one the player wants untouched. Freehand fluency on a mouse proves little about either case.

**Immersion does not require simulated paperwork.** Markers washing away, batteries running out and workers misunderstanding symbols could all become mechanics, but each adds a failure for the player to diagnose. Spend that complexity on the ecosystem first. Likewise, a drone that reveals every prey animal makes hunting administration rather than hunting; a drone that handles transport and construction may make colonists unnecessary. Start with observation and marking as its actual limits.

**Scale the intention, not the spectacle.** A hundred colonists do not need a hundred approval conversations or a marker on every voxel. Aggregate by worksite, expose the dominant obstruction, and let the player inspect an individual when the reason matters. Preserve local truth: one frightened worker does not mean the whole site refuses, and one bold volunteer does not make the site safe.

**The player needs a reliable way to stop harm.** Undo the unexecuted part of an instruction immediately; cancel future jobs and release reservations. Already felled trees and opened rock remain real consequences. Show what completed before cancellation, and make revisions replace old limits rather than leave two contradictory instructions active. This is particularly important when the interface speaks in outcomes: an old undertaking must not quietly resume destructive work after the player thought they had ended it.

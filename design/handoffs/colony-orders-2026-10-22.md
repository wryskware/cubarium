# Handoff: how the player gives the colony its orders (for Wrysk's separate thread, 2026-10-22)

Wrysk, 2026-10-22, on the tool-bar question: "A would be fine but B has me thinking like can we maybe come up with a
different way of doing things for this game thats like more immersive. in fact, why dont i start a new thread on it,
and when we're done, ill have it ping you the results". This note gives that thread the state of play. Nothing in it
is a decision unless it says it's his call.

## Where things stand
- **His calls that bind.**
  - Colonists are real sim animals plus a jobs system, about 1 m (8 voxels) humanoid settlers. The first slice is
    1–2 dozen, growing toward ~100 (`design/colony-p1-plan-2026-10-21.md` "Wrysk's calls").
  - Timberborn-style free camera, smooth and antialiased.
  - Meat is the staple food for now and farming comes later (2026-10-22).
  - The UI design language is his (pixel Neon diorama; memory "UI design language").
  - Art and look are his.
- **A default he didn't veto (P1 plan line 50).**
  - Indirect control: the player marks what should be done (designations), and the nearest free colonist takes the
    job.
  - No eco-health score or forecast meter.
- **The sim side is agnostic about the interface.** Jobs come from designations (an area or a thing plus a job kind),
  then a serial assignment pass, claims, and blocked reasons ("unreachable", "no reachable store", …) the UI can show.
  Built so far, on the `colony-int` branch:
  - fell, gather, hunt + butcher, dig, haul, build (store, workbench, shelter), eat, sleep;
  - crafting is a stub. A cooked meal needs the animal save to know "cooked", which is about a day's work.
  - Plan sections 2.3 (designations, assignment, claims), 2.5 (needs and the job/body handshake) and 2.7 (Godot).
- **What the tool-bar proposal was (option A).** A bottom bar: Fell, Gather, Hunt, Dig, Build ▸, Cancel. Drag a box or
  click one thing. Colonist chips along the top showing job, hunger, rest, fear and blocked. A patch panel opens on a
  click on bare ground.
- **Option B.** Click a thing to get a small menu (Fell this tree, Hunt this grazer, Dig here).
- **Open.** Whether crafting stays in P1. Option A was paired with dropping it for now; he hasn't answered.
- **Waiting on this thread.** UI-SHELL (the colony HUD in `game/ui/colony/`) and UI-LIVE. The sim jobs keep going
  meanwhile.

## What the main session needs back
The order-giving model: what the player does, what they see, and what the colonists respond to. Plus any new sim
needs it creates, such as a colonist the player speaks to, priorities, or a leader body, so the jobs layer can be
checked against it. Ping the main session with the result (SendMessage; `ListAgents` shows it).

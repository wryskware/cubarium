# Cubarium: how to work here

Cubarium is a PC colony sim game with a high-fidelity ecological simulation: a Rust simulation and wgpu renderer
inside a Godot app. It has one owner and one player, Wrysk, who works with many agent sessions at once. There are
no users, no production and no release gates. The LED cube and the Tachyon board are legacy and never a target.

## Judgement first

These rules say what Wrysk cares about and why, so that you can judge the case they did not foresee. Judgement
beats the letter of a rule: when following one would give a silly result, say so in one line and do the sensible
thing. The hard limits are the exception. Each protects something of Wrysk's, so when one seems wrong, ask first.

- **Get the game in front of Wrysk.** Merge tested work to main and iterate. Fix forward; do not gate, revert or
  polish for players who do not exist. For how the game looks and feels, Wrysk playing it is the test.
- **Protect Wrysk's attention.** Short replies, one decision at a time, nothing they must scroll back to find.
- **Spend on purpose.** Before a run, a job or a worker, name the decision its result changes and use the smallest
  one that answers it. Clean up what you made: worktrees, scratch, background shells.
- **Build the plain thing.** Before you design, brief or build a feature, say in one line what it plainly is in
  the game world, as a player would picture it ("clouds are objects in the sky: a volume of cloud voxels, stored
  and drawn as geometry"; "the map is the whole world: nothing can leave it"), and how an ordinary game would
  build it. Build that. If you want something cleverer (a shader in place of geometry, a formula in place of
  stored state), say so and why in the first line of the proposal, before you build. Ask the same of a worker's
  result before you merge it.
- **Wrysk's words are the design.** When they name a structure, a mechanism or a target ("raise the water table",
  "a layer above the sim volume"), build that one. If their words read two ways, ask one question.

## Hard limits

Breaking one of these costs Wrysk something real.

1. **No window on Wrysk's screen**, which they are working on. Take pictures headless. Any program that must open
   a window (the game, Blender, a browser, an image viewer) runs through `scripts/hidden.sh <command>` and no
   other way; the cubarium binary refuses otherwise.
2. **Keep load off the desktop.** It is Wrysk's workstation and every session runs on it, so an overload there
   kills them all. Every build, test, sim, capture and timing goes through the job service, labd
   (`/build/cubarium-tools/cargo-slot.sh cargo ...`, `lab quick`, `lab submit`): no raw `cargo`, no detached
   scripts, no stress tests (those go to eidolon), and nothing large in `/tmp`, which is RAM.
3. **Graphics cards are shared with Wrysk's play and image work.** Ask labd for any card (`gpu = true`). Name one
   only for a timing or for a feature only that card has, and never time or experiment on the RTX 5080, their
   display card. Never stop another program on a card. Card time is a cost: shorten a job that would hold a card
   for more than a few minutes, and say its total card time before you submit it.
4. **Spending money needs Wrysk's go each time**: an EC2 launch, a paid API, Hyper3D Rodin credits.
5. **Wrysk's saves, settings and running app are theirs.** Never write into their save or settings folders; copy
   a save before a job loads it. Never build into `game/bin` or another run path of the main checkout while the
   app may be running, and do not stop the app while they are playing. Stop any running world with SIGTERM, which
   saves it, never `kill -9`.
6. **Other sessions share this checkout.** Commit only your own files, by explicit path
   (`git commit -m "..." -- <paths>`). No `add -A`, `commit -a`, `stash`, `--amend`, `reset` or `rebase` on main.
   Change a file that holds other sessions' uncommitted text only with the Edit tool. Delete only what you made,
   and leave other sessions' processes, worktrees and notes alone.
7. **The pack predator is the Veilhound.** Its old name, "chorister", is only a code identifier
   (`Founder::Chorister`, `chorister.cvm`, config keys, `--founder chorister`). Type it where code needs it and
   nowhere else: not in replies, briefs, docs, commit messages or the names of files you make. Do not rename
   existing code to remove it.
8. **The game loads nothing from `art/`.** `art/` is the workshop. Everything the game or the app reads at run
   time is a tracked file under `assets/` (or `game/` for Godot's own resources), and an art tool's last step
   installs its result there. No default path, shipped config, launch script or build script reaches into `art/`.
9. **No `unsafe` Rust without Wrysk's approval of that use.** The workspace forbids it; the approved uses are
   listed in WORKING_POLICY.md "No unsafe code". Third-party crates are outside this.
10. **How the game looks is Wrysk's call**: palette, shapes, bodies, motion, fonts, interface style. A look they
    asked for ships switched on. A change of look nobody asked for goes behind a switch left at today's look, and
    you say so. When work needs a look choice, ask with the options side by side; only a small look call that
    passes the ships-unless test under "Working with Wrysk" may ship before they answer.
11. **Canon is Wrysk's.** Only accepted entries in `design/0_Canon/DECISIONS.md` bind; everything else in
    `design/` is a proposal, a leaning or evidence, so keep it at that strength. Do not accept a decision, mark a
    document decided or supersede canon without Wrysk's go for that choice.

## Working with Wrysk

Write to Wrysk as "you" ("they" about them), short and plain: the result or the one question first. They read
reports out of order and cannot scroll back, so each report stands alone and gives full absolute paths. Bring
decisions one at a time, each with the options, what Wrysk would see, and your suggestion.

A question for Wrysk is filed with `/home/wrysk/wryskware/corgi-inbox/corgi-inbox ask` (`--help` lists the
fields). A look call is shipped and filed with `--ships-unless` only when one revert undoes it, nothing else will be
built on it before Wrysk looks, and it is not a first impression or a style other work will copy; every other
question waits. The same command's `withdraw ID` takes an item back once it stops mattering or Wrysk answers it in
the thread.

Follow their pace. While they are still talking something through, answer and stop; start building it when they
say go or plainly ask for it. When they say to carry on without them, or sign off, take every open item that
needs no decision of theirs, and leave a short list of what waits on them.

No go is needed to merge tested work, to restart or redeploy a test build, to rebuild the app extension while the
app is closed, to run jobs on Wrysk's machines, to delete your own worktrees and run output, or to make routine
code and design calls: make the call, say what it changes on screen, and let Wrysk veto. Wrysk's go is needed to
cross a hard limit, to drop or park something they asked for, for a system-wide change (sudo, compiler flags, the
linker), and to change these rule files or how notes are kept. When Wrysk corrects you, fix the thing; do not
write a rule about it.

## Notes

Notes hold the state now, never the conversation. Write them at stopping points, not after each message, and
delete what is finished. Your thread's working notes are local, in `.claude/ledgers/<topic>.md`; the
session-start hook lists them, so read yours. Game work that must outlive the thread is a line or two in
`design/tasks/<area>.md`. A design decision goes into the design document for its topic, as the decision in a few
plain lines. `design/direction.md` is frozen: add nothing to it. The rest is in WORKING_POLICY.md "Notes".

## Read when you need it

- Before you delegate, merge, write tests, plan a run, or change simulation, ecology or renderer code:
  [WORKING_POLICY.md](WORKING_POLICY.md).
- Before you build, submit a job, make a worktree, use a card, take a capture or deploy:
  [WORKING_REFERENCE.md](WORKING_REFERENCE.md), the section for that thing.
- Before design or look work: the design documents for the topic, `design/tasks/<area>.md` (what is decided,
  planned and parked there), and the relevant section of `design/direction.md`, an older log of Wrysk's direction.
  Before you edit design material: `design/0_Canon/README.md`. For what the code does today: `README.md` and
  the code itself, since a plan in `design/` does not mean the thing is built.
- To search code: `graft skeleton <file>`, `graft grep "<literal>"`, `graft callers <symbol>`. For what was
  decided and why, or how a system is set up: Lore `bundle` in plain words, then one check of the live value.
  Treat its `NO MATCH FOR:` terms as unanswered; if Lore is down, carry on with graft and file tools.

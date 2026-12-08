---
design_status: proposal
last_reviewed: 2026-12-08
decision_refs: []
---

# Handoff: finish splitting design/archive/direction-2026-12-08.md into topic documents

Written by the design-review thread (cubarium-b2) for a new Opus thread, on Wrysk's go (2026-12-08: "a new
Opus thread, from a handoff the review thread writes with the method and your rulings; it brings you only
real questions").

## What this is

`design/archive/direction-2026-12-08.md` is a frozen log of Wrysk's direction: 277 entries, most written as a record of a
conversation. Each entry is to become the decision itself, in a few plain lines, in a standing document for
its topic. Two documents are done and checked against the log; sixteen destinations remain. You run the
rest: one worker per document, an independent check of each, and only real questions to Wrysk.

## Read first

- The plan: `/archive/keep/cubarium/2026-12-08-rules/direction-split-plan.md`. "How to move an entry" is
  the method; "Destinations" is the document set; the table at the end has every entry, its destination
  and a tick when moved. Its line numbers refer to
  `/archive/keep/cubarium/2026-12-08-rules/before/repo/design/direction.md.working-copy`.
- The two finished documents, as the standard to match: `design/water.md` (sections "The water cycle" and
  "How the water is stepped", commit bc5d55adf) and `design/colony.md` (commits 7671c6804, 87a5b677e,
  9692e74f9).
- `AGENTS.md` hard limits 6, 7 and 11, and "Notes".

## Rulings (do not reopen)

- **Strength is kept exactly.** An idea stays an idea, a leaning a leaning, "for now" stays "for now",
  "maybe" stays "maybe", "should" stays "should". Nothing is stated as decided unless it cites a D-entry of
  `design/0_Canon/DECISIONS.md`, and the ledger is not touched.
- **Quotes:** at most one short quote per entry, and only where Wrysk's wording is the specification (a
  number, a name, a limit said their way).
- **No dated file is a home.** The demo entries went into `design/colony.md`, not the dated checklist. By
  the same call, the five entries the plan sends to `design/rimling-bird-bellwing-2026-12-03.md` go into
  `design/fauna.md` under their own heading, with a pointer to that plan. Wrysk can veto either.
- **Organise by subject, not by date**, in the present tense: what the game does or should do, as a
  player would picture it.
- **Leave out the wrapper**: the occasion, who was offered which option, what Wrysk was being shown,
  remarks about how agents work, measurements that only justified a choice, and "not built" notes. Keep
  the reasons and every pointer to a plan, research note or picture.
- **Newer wins.** A superseded call is left out, with a line in the plan's table saying what superseded it.
  Nothing is dropped without such a line.
- **The pack predator is the Veilhound** in everything written.
- **`design/archive/direction-2026-12-08.md` is not edited** until the last step, and that step needs Wrysk's go.

## What the two trials showed

- Workers at Opus high keep strength and reasons well. A long conversation-style entry compresses about
  two to one when its calls are sorted under their subjects (the 201-line demo entry became about 95 lines
  holding some 30 calls).
- The two faults found in checking, both small and both of a kind to look for: a "should" softened to
  "maybe" inside a pointer's one-line summary, and an open question the log never asked, invented to fill
  a gap. Check summaries and "Open:" lists hardest.
- Each document needs a few temporary pointers back into the log for entries not yet moved (four in
  `design/water.md`, seven in `design/colony.md`, listed at each document's end). They are resolved in
  the last step.
- The colonist-model calls now in `design/colony.md` ("The demo's colonist models") are art direction.
  When `design/art-direction/standing-picks.md` exists, move them there and leave one line behind. The
  "Colony HUD" entry stays with the interface document.

## How to run it

1. **Order**: the plan's "A suggested order", less what is done. Interface, the Veilhound, then ecology
   balance, fauna, flora, then renderer look, sim speed, saves and app, then art, then pillars, setting,
   ideas and the design map. Art comes late on purpose: it is mostly Wrysk's reactions to pictures, where
   the picture paths and the exact reaction matter most.
2. **One document, one worker** (`opus-high`, labelled `<TOPIC>-SPLIT`). The brief that worked is short:
   the objective and the one destination; the plan sections and the two finished documents to read; the
   rulings above; that the live log is diffed against the working copy for new entries in its part; the
   frontmatter (`design_status: leaning`, or `exploration` for a document of ideas, `last_reviewed`,
   `decision_refs: []`); one line added to `design/README.md` with the Edit tool; the rows ticked in the
   plan's table; one commit by explicit path; and a report with a source-to-section table, every quote
   kept and why, every entry that would not compress cleanly, every temporary pointer, entries of another
   topic found among its own, and one-line questions for Wrysk (the worker does not ask them itself).
   A destination that already exists is edited in place: merge, do not duplicate what it already says.
3. **An independent check of each document** by a second, fresh worker that is given the new document
   and the original entries, not the first worker's report. It reports every place where meaning,
   strength, a reason or a pointer changed. You fix what it finds and read the result yourself before
   moving on. Do not skip this for the look and art documents.
4. **Several documents may run at once** when their entries do not overlap. Two workers must never edit
   the same destination or `design/README.md` in the same minute: give README lines to one writer.
5. **Questions for Wrysk.** Most worker questions are answered by what is built or already on a task
   list (`design/tasks/`); answer those yourself. File a real one with
   `/home/wrysk/wryskware/corgi-inbox/corgi-inbox ask`, readable with no context. Do not report each
   finished document to Wrysk; keep one running list and give it when they ask or at the end.
6. Working notes in `.claude/ledgers/direction-split.md`: which documents are done, checked and
   committed. State only.

## The last step (after every row is ticked)

- Resolve every temporary pointer in the new documents so that none leads into the log.
- Update what still points at the log: the `Detail: design/archive/direction-2026-12-08.md ...` lines in `design/tasks/*.md`,
  the "Notes" parts of `AGENTS.md` and `WORKING_POLICY.md` (rule files: on Wrysk's go only), and the 104
  tracked files that cite it, 82 of them in code, config and game files, most by entry title.
- Ask Wrysk what happens to the old path. The review thread's suggestion: move the file to an archive
  folder and fix the citations in one mechanical pass, so nothing points at an empty place.
- Give the design map, `design/README.md`, one pass of its own: it was last reviewed 2026-09-18.

## Done means

Every row of the plan's table is ticked or carries its reason; each new document has been checked
against the log by a second reader; no document points back into the log; Wrysk has ruled on the old
path; and Wrysk has been given the list of documents with one line each.

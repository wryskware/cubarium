- Keep the independent test-author pass; ground its expectations in requirements before reading implementation details.
- Test meaningful behavior with the smallest realistic setup, using real collaborators where practical.
- Control nondeterminism and bound execution; real I/O and clocks belong in selected boundary tests.
- Preserve retuning freedom: test mechanisms, invariants and justified tolerances, never default numbers or world hashes.
- Remove repeat-run campaigns and mandatory mutation checks; keep both prompts short and respect desktop/job limits.

# Test practices for AI coding agents

Research and recommendations by Astra, 2026-10-18. Only this report is changed.

## 1. Findings

I searched the web and read primary practice accounts, official documentation and research papers, alongside all five supplied files. The recommendations below are a synthesis for Wrysk's projects, not claims that the literature establishes one universally optimal testing method. Company experience is contextual; empirical studies have sampling limits; an agent prompt is not a proven guarantee of test quality. Khorikov is represented by his published book excerpt and his own explanatory articles, not a claim to have read the entire book during this review.

### Start with a behavior and an independent reason it is correct

An oracle is the rule that tells a test whether the result is right. Requirements, a hand-worked example, a mathematical law, an external protocol specification or a trusted independent implementation can supply it. Reading code is necessary for calling APIs and finding edge cases; copying its decisions into the expected-value calculation gives the same bug two opportunities to agree with itself. A test should identify a plausible wrong behavior and contain an assertion that distinguishes it. The [test-oracle survey by Barr et al.](https://philmcminn.com/publications/barr2015.pdf) explains why supplying inputs alone does not solve testing.

For agents, preserve the separate authoring pass, preferably specifying behaviors and expectations from the brief before examining the patch. Then inspect the patch to find omissions and integration risks. A separate agent with the same mistaken premise is not an independent oracle. Keep useful implementer tests: they are evidence with limitations, not worthless evidence. This workflow recommendation reduces anchoring; the reviewed evidence does not establish that a particular model, effort setting or separate-agent arrangement guarantees independence.

A [2024 study of CoverAgent and CoverUp](https://arxiv.org/html/2412.14137v1) found that passing-test filters can discard bug-revealing tests and retain assertions that encode faulty behavior. Its controlled dataset includes student programs, so do not extrapolate a universal failure rate. Its actionable lesson is strong: a failing generated test needs diagnosis, not automatic repair until it agrees with the implementation.

### Make a unit a coherent behavior, not necessarily one function or class

Tests should survive a refactor that preserves the contract. Exercise a stable interface and assert returned values, externally meaningful state or effects. Private helper names, internal collections and incidental call order usually are not contracts. A public method can still expose implementation detail; visibility alone does not decide what deserves protection. Khorikov emphasizes regression protection, resistance to refactoring, fast feedback and maintainability in [*Unit Testing Principles, Practices, and Patterns*](https://enterprisecraftsmanship.com/files/Unit-Testing-Chapter-1-Excerpt.pdf).

One behavior can involve several real objects, functions or modules. Conversely, one function can require several cases. Test isolation primarily means tests do not interfere with one another; it does not require replacing every collaborator. Google's [unit-testing guidance](https://abseil.io/resources/swe-book/html/ch12.html) explicitly organizes tests around behaviors instead of methods. For Wrysk, prefer a tiny ecological mechanism, scheduler transition or UI interaction over a test for every helper.

### Treat pyramid and trophy as cost arguments, not quotas

The pyramid favors many cheap focused checks and fewer expensive broad checks. The trophy emphasizes integration confidence, especially for frontend applications. Neither establishes a universal percentage. Fowler explicitly allows broad tests to replace lower-level ones when they are cheap, reliable and maintainable; Dodds also explains when a focused unit check is more appropriate than integration. See [Fowler's pyramid](https://martinfowler.com/bliki/TestPyramid.html) and [Dodds's comparison](https://kentcdodds.com/blog/static-vs-unit-vs-integration-vs-e2e-tests).

**Recommendation:** use the cheapest scope that can expose the failure, then cover important real boundaries that doubles omit. Rust mechanisms may need mostly in-memory tests. A scheduler also needs selected persistence/process checks. A Godot shell or web frontend needs checks of wiring, lifecycle and user interaction. Merely labeling most tests “unit” does not optimize confidence or cost. Avoid testing the identical edge-case matrix again at every layer.

### Separate scope from resource size; aim for hermetic tests

Google's small/medium/large categories describe execution restrictions, not just how much code runs. Small tests exclude external I/O; medium tests can use local processes and localhost; large tests can span machines. The historical [test-size table](https://testing.googleblog.com/2010/12/test-sizes.html) is Google's policy, including its time allowances, not a budget to copy. Its later [testing overview](https://abseil.io/resources/swe-book/html/ch11.html) explicitly distinguishes size from scope.

Hermeticity means controlling the test's inputs and environment sufficiently to set up, run and clean up reproducibly. A real database in an isolated test environment can be hermetic; a test using a fake can still leak global state. Own temporary paths, test data, environment changes and service lifetimes. Use allocated ports rather than hard-coded shared ports when sockets are the boundary under test. Prefer no external services in the default suite. Necessary nonhermetic checks must be identified and separated, with their limitations reported.

### Beck's desiderata describe tradeoffs, not a speed-only mandate

Kent Beck's [Test Desiderata](https://testdesiderata.com/) include isolation, composition, determinism, speed, low authoring cost, readability, sensitivity to behavior, insensitivity to structure, automation, diagnostic specificity, production relevance and confidence. The source explicitly recognizes tensions between them. A fast test that asserts nothing useful fails the point; an exhaustive but unreadable test can cost more than it protects.

For agents, the useful operational subset is: clear setup/action/assertion, a behavior-revealing name, independent fixtures, meaningful assertions, small cost and a useful failure message. Prefer a few decisive cases over generated volume. One behavior may need several assertions: checking both sides of a transfer is sensible. “One assertion per test” is not a useful universal rule. Simple tables can remove duplication; a custom test mini-framework often hides the very reasoning a reviewer needs.

### Prefer real collaborators; use doubles at deliberate boundaries

Fowler distinguishes stubs supplying answers, fakes providing simplified working behavior, spies recording interactions, and mocks checking expected interactions. His [Mocks Aren't Stubs](https://martinfowler.com/articles/mocksArentStubs.html) describes the classical and mockist/London approaches without declaring an uncontested winner. London-style interaction tests can help design collaboration protocols and localize failures; their cost is coupling to those interactions.

**For agent-authored tests, favor the classical approach:** use cheap real collaborators, then a small fake or stub where needed. Assert interactions when the interaction itself matters—for example, exactly one externally visible launch request, or no write after validation fails. Avoid asserting that an internal query happened three times merely because today's code does that. Never replace the behavior being tested and then assert the replacement's canned answer. Google also [prefers real implementations](https://abseil.io/resources/swe-book/html/ch13.html), while acknowledging fidelity and maintenance costs for fakes.

Khorikov's [managed/unmanaged dependency distinction](https://enterprisecraftsmanship.com/posts/when-to-mock/) explains why an owned database often deserves real integration tests while an externally visible message can be checked with a double. Apply the reason rather than making every test start a database. An in-memory dictionary cannot establish SQLite transaction or locking correctness; an in-memory SQLite database does not establish disk durability. Reuse established doubles; do not construct an elaborate parallel implementation just to avoid a small real boundary test.

### Create useful seams without demanding an architectural rewrite

Feathers's seams are substitution points that let testing alter a dependency without editing the consuming behavior each time. They can be parameters, interfaces, linking choices or other existing extension points, not necessarily a new abstraction hierarchy. See [Feathers explaining seams](https://www.infoq.com/podcasts/working-effectively-legacy-code/) and [Fowler's illustrated account](https://martinfowler.com/bliki/LegacySeam.html).

Sans-I/O separates protocol decisions from performing I/O; it can still maintain mutable internal state. It is not synonymous with a wholly pure program. The [Sans-I/O rationale](https://sans-io.readthedocs.io/) emphasizes reusable logic independent of the I/O framework. This fits schedulers, retry logic and simulation stepping well. Test the real decision logic using explicit events/time, then selected adapters. An independent test pass should report a missing seam; production refactoring belongs within an authorized implementation scope.

### Control time and scheduling; retain a real execution watchdog

Use supplied time or virtual timers for deadlines, expiry and backoff. Test just before, at and after a meaningful deadline with a small explicit configuration. Use signals or controlled event ordering for readiness, not “sleep long enough.” A fake clock alone does not control a timer queue, OS thread scheduling or every clock API. Seeded randomness alone also does not control these things.

A real monotonic deadline is appropriate for a test harness waiting on a real process. Keep that watchdog independent of the simulated clock, so frozen simulated time cannot disable it. A runner/process timeout can cover otherwise uninterruptible waits; setup and teardown need bounds too. Keep concurrency controlled at important interleavings rather than trying to provoke races with desktop load. These are design recommendations informed by the flakiness evidence below, not a promise that one run proves determinism.

### Fix flakiness according to its cause

[Luo et al. (FSE 2014)](https://www.cs.cornell.edu/courses/cs5154/2021sp/resources/LuoETAL14FlakyTestsAnalysis.pdf) studied 201 likely flakiness-fix commits across 51 projects. Leading causes included asynchronous waiting, concurrency and test-order dependencies; other causes included time, randomness, resources, network and floating-point behavior. Some failures exposed actual production bugs. [Microsoft's ICSE 2020 study](https://www.microsoft.com/en-us/research/publication/a-study-on-the-lifecycle-of-flaky-tests/) likewise found asynchronous calls prominent, and observed that purported fixes sometimes did not remove flakiness. [Google's analysis](https://testing.googleblog.com/2017/04/where-do-our-flaky-tests-come-from.html) found correlations with test resource size, not proof that a particular test tool causes flakes.

Check shared state, leaked tasks, ordering assumptions, environmental dependencies and inadequate synchronization first. Retries can mask failures; do not use them to claim a fix. But “never adjust a timeout” is too absolute: a watchdog that is below normal startup cost can itself be wrong. Change it only with a reason, within project limits, and without treating elapsed time as proof of readiness. Wrysk's choice to prohibit repeat campaigns is reasonable as a workflow budget; it means accepting that inspection plus one successful run is limited evidence, not proof of no flakes. Diagnose an observed failure with targeted work, not automatic stress repetitions.

### Use property tests when the property earns its machinery

[QuickCheck](https://www.cs.tufts.edu/~nr/cs257/archive/john-hughes/quick.pdf) established checking stated properties over generated inputs; [Hypothesis's stateful testing](https://hypothesis.readthedocs.io/en/latest/stateful.html) extends this to action sequences. Useful targets include parsers, ordering, idempotence, serialization and state transitions. A generated test needs a meaningful property, relevant input distribution, bounded sizes/steps, and understandable counterexamples. Keep explicit boundary examples alongside it.

Do not assert “properties beat examples” universally. A handful of cases is often clearer for a small finite decision table. Round-tripping can miss matching encoder/decoder bugs; an unchanged old implementation can share the new implementation's bug. Use a separately justified reference when available and say whether the claim is correctness or merely compatibility. A filter that rejects almost all generated inputs can make a property effectively empty.

Use the project's reproducible generation settings, preserve minimized failures and record replay information. [Hypothesis documents](https://hypothesis.readthedocs.io/en/latest/reference/api.html) deterministic generation, example counts and shrinking; one fixed seed forever is not comprehensive exploration. A small bounded property test is testing production behavior across inputs, not a repeat-run flakiness campaign. It is still subject to Wrysk's cost limits; unbounded fuzzing and seed sweeps are not authorized.

### Borrow deterministic simulation's architecture, not its industrial workload

[FoundationDB](https://apple.github.io/foundationdb/testing.html) runs production logic with simulated environment behavior and deterministic scheduling, and also uses live/hardware testing. [TigerBeetle's VOPR](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md) controls clocks, network and storage, with failures replayable from a seed and code revision. Their success is evidence for controllable dependencies and fault injection, not evidence that setting an RNG seed makes arbitrary threaded code deterministic.

For Wrysk, use a tiny event sequence to exercise a failure/recovery path. Check safety (“no duplicate completion”) and, where required, progress after recovery (“an eligible job eventually launches under stated conditions”). Reuse the real core, not a test-only reimplementation. Simulation only covers its model: OS adapters, engine lifecycle, drivers and true concurrency can need separate focused checks. Do not adopt their continuous fuzzing campaigns or put synthetic load on the desktop. This technique for testing software is also distinct from validating whether an ecological simulation is scientifically realistic.

### Test simulation mechanisms and numerical laws without freezing tuning

Use hand-built states and explicit test parameters, not today's defaults. Setting a fixture's transfer amount to 3 is legitimate; asserting that the product default must remain 3 is not. Where the test intentionally reads configuration, derive the contract relation independently from its meaning, not by calling the production helper to compute “expected.” A mechanism test should still fail if the mechanism ignores that parameter.

Useful checks include finite results, valid ranges, permitted transitions and conservation with explicit sources/sinks. Conservation alone is weak: a broken implementation doing nothing conserves everything. Pair it with a small directional or exact mechanism example. Metamorphic tests compare related executions when exact answers are difficult: relabeling equivalent entities should preserve corresponding results, for example, **only if the model actually promises that symmetry**. Boundary conditions, ordering and nonlinear rules can invalidate an attractive relation. Research on [metamorphic testing and the oracle problem](https://doi.org/10.1109/TSE.2013.46) supports the technique, not arbitrary assumed laws.

For inexact arithmetic, justify tolerances from scale, precision, conditioning and the required accuracy. Combine relative and absolute tolerance when appropriate; near-zero comparisons need particular care. One common rule is `abs(a-b) <= max(abs_tol, rel_tol * max(abs(a), abs(b)))`. [PEP 485](https://peps.python.org/pep-0485/) explains this form and its limits. Check non-finite values explicitly when forbidden. Do not use a universal epsilon, demand exact equality for every float, or widen tolerance just to pass. Exact checks remain useful for exact quantities and deliberately exactly representable examples.

Reject generated-world hashes, pinned population/score/default values, and “today's balance looks right” gates. Long equilibrium, convergence, distribution or scientific-validation studies can be valuable separately, but the ordinary suite must not smuggle them in. Follow Cubarium's stricter study conventions; elsewhere let the project's domain and budget decide the distinction.

### Use snapshots selectively, with an accountable expected result

Small approved golden files can protect a stable file format, diagnostic or UI output. They are not inherently bad, nor inherently independent evidence: an unreviewed recording only captures current behavior. [Jest's official guidance](https://jestjs.io/docs/snapshot-testing) calls for focused, readable snapshots, review and determinism, and warns against regenerating them without investigating failures.

Prefer semantic assertions where they state the requirement more clearly. Review any baseline against the intended contract; normalize only irrelevant variation; never bulk-accept changes to obtain green. A screenshot may verify appearance but does not demonstrate keyboard behavior, interaction or persistence. Wrysk's no-tuned-number/no-world-hash rule remains absolute, including when such values are buried inside a snapshot. Characterization of legacy behavior can be useful, but label it as preservation of reviewed behavior, not proof that the behavior was correct.

### Mutation testing is useful evidence, but not a default assignment

Mutation testing deliberately changes production behavior to see whether tests notice. **Yes, even a quick spot-check is testing the tests.** It can expose a missing assertion or a mock that bypasses real code. It does not prove the asserted requirement is correct, and a survivor can be equivalent or irrelevant rather than a genuine testing gap. Google's [industrial mutation study](https://research.google/pubs/an-industrial-application-of-mutation-testing-lessons-challenges-and-research-directions/) reports useful selective application while explaining why exhaustive mutation adequacy is expensive and undesirable.

**Recommendation: remove mandatory mutation execution, including “one per important test.”** Default to a cheap inspection question: what plausible wrong behavior would this assertion reject? This is not a mandate to invent a mutation report. If a future brief explicitly requests a focused check on a consequential, unclear assertion, one meaningful mutation with a targeted run may earn its cost. It must fail for the intended behavioral reason, not a compilation error; use an isolated workspace, restore it, and obey the same resource limits. No automatic tool installation, suite-wide campaigns or mutation-score quotas. Where permitted by project policy, reproducing an actual bug before its fix gives more direct evidence than manufacturing a mutant.

### Review AI tests for assertion strength and marginal value

The evidence is more specific than “models write worse tests than production code.” [TestGen-LLM at Meta](https://arxiv.org/abs/2402.09171) demonstrated useful accepted additions after filtering; coverage improvements are not proof of oracle correctness. [Research on LLM test smells](https://arxiv.org/abs/2410.10628) found maintainability problems such as unexplained constants and unclear assertion failures in its studied models. [Hora and Robbes (MSR 2026)](https://andrehora.github.io/pub/2026-msr-agents-over-mocked-tests.pdf) observed more mock-adding activity in agent test commits in Python/JS/TS repositories. That observational result does not establish that every additional mock was unnecessary or that all current agents behave alike.

These practical review questions combine those findings with Wrysk's observed problems; they are not measured prevalence claims:

| Failure mode | Instruction that changes behavior |
| --- | --- |
| Tautology or copied algorithm | Explain the expectation independently; do not compare a result with itself or a duplicated production calculation. |
| Testing the mock | Trace the assertion through real production behavior; never stub the behavior being checked. |
| Overfitting implementation | Assert the contract; a behavior-preserving refactor should normally leave the test intact. |
| Over-mocking | Start with real cheap collaborators; justify the boundary being replaced. |
| Vacuous property or weak assertion | Ensure relevant inputs reach the behavior and the assertion rejects a plausible defect. |
| Excessive volume | Reuse existing coverage; add distinct risks, not permutations or a test for every accessor. |
| Making green the objective | Investigate failures; correct a mistaken oracle only with independent justification. |

Coverage is useful for locating unexercised branches, not a score to maximize. Names, assertions and fixtures should make failures understandable without a separate essay per test. Use the existing project's framework and test commands; a new framework is a maintenance commitment, not a routine consequence of adding tests.

## 2. What's wrong with the current guidance

### `current-claude-md-tests-section.md`

- **Keep:** separate authoring, independently derived expectations, bounded waits and opposition to weakening assertions merely to pass.
- **Overstates evidence:** “green tests are not evidence” should become “not sufficient evidence.” Useful implementer checks should not be discarded. Independent authors can share the same blind spot. Model routing belongs to the configured workflow, not a general testing principle.
- **Overgeneralizes one daemon incident:** “No wall clock,” “no real ports or network,” “in-process” and “milliseconds” describe a preferred fast-test tier. They exclude legitimate process, persistence, engine and timing-adapter checks if read universally. A harness deadline necessarily measures real elapsed time.
- **Confuses repeatability with speed:** correctness should not depend on machine speed, but runtime inevitably does. Seeding cannot control schedules; immutable shared data is not the same as mutable shared state. Resource ownership matters more than a blanket “no shared state.”
- **Missing:** observable behavior/refactor resistance, deliberate double boundaries, relevant negative cases, fixture cleanup, numerical/configuration policy, avoiding duplicate tests and honest reporting of unrun checks.
- **Cosmetic exemption is too categorical:** no new automated test may be needed for a purely visual adjustment, but a screenshot is not always sufficient verification. Match review to what changed.

### `current-test-author-agent.md`

- **Keep:** project precedence, scoped work, independently justified expectations, failure cases, small fixtures, real execution once and reporting defects rather than silently repairing production.
- **Delete speculative explanations:** claims that tests are the least-reviewed training material and models categorically write weaker tests are not established by the cited research. Wrysk's observed daemon incident is useful local evidence, not a cross-language law or universal 20× multiplier.
- **Resolve conflicting authority:** “add the smallest seam” authorizes production changes, while the later instruction forbids fixes outside the brief. Report the seam unless implementation work is in scope. Likewise, “test the core, not the process” omits bugs in the actual shell.
- **Replace absolutes with scoped rules:** clock, network, shared-state and millisecond bans; “every lock acquisition has a timeout”; and “never longer timeouts.” A runner-level watchdog plus meaningful local deadlines is more general than forcing timeout-capable APIs everywhere.
- **Correct double guidance:** a real temporary filesystem or real disposable SQLite database may be simpler and more faithful than an in-memory fake. Do not default to building infrastructure fakes. Test important real adapters deliberately.
- **Correct property guidance:** “a seeded property beats examples” is unjustified. Round-trips and old/new equivalence have correlated-error blind spots. The prompt lacks input-size, sequence-length and shrinking budgets.
- **Delete mandatory mutations:** they directly impose the extra meta-testing Wrysk questioned, add rebuild/restore cost, and risk interfering with other workers. “For each test, name the bug” should usually be satisfied by a clear name/assertion, not a repetitive return-format obligation.
- **Fix contradictions and missing ecosystems:** `go test -count=N` suggests the repeat runs the prompt otherwise rejects. Hints omit Godot and web, and should not imply modern .NET APIs exist in every Unity runtime. Use installed, supported tools; avoid automatic installation.
- **Fix run policy:** `timeout 270` is Unix-specific and does not alone express a portable hard ceiling including termination grace. “Never wait on a job” should mean no blocking tool call or polling loop; submitting long work to the daemon and later reading status/results is legitimate. Do not report a submitted job as a passed check.
- **Add explicit instructions:** behavioral assertions, useful real boundaries, cleanup on failure, distinguishing bad code from a bad expectation, and coverage/count restraint. Snapshot review alone is not an independent specification, though a deliberate small baseline can be useful.

### `proposal-pasted-by-wrysk.md`

This file is a supplied summary of the proposal, not its verbatim original. Its strongest parts are independent expectations, bounded execution and event-driven testing. Its central mistake is turning one performance investigation into a universal architecture and test strategy. The recorded improvements included SQLite settings, synchronization and parallel execution; that does not show that all useful tests must avoid real processes or databases.

The 20–50 parallel repeat runs and per-test mutation demonstrations are expensive standing obligations. The repeated prose makes the global rules harder to retain. The proposed lints and enforcement should follow a real recurrent problem, not become an automatic tooling project. Section 5 below gives specific adoption decisions.

### `cubarium-working-policy-tests.md`

This is a local constraint to obey, not a global template. Its small hand-built inputs, short runs and prohibition on frozen tuning fit Wrysk's ecological development workflow. Keep those constraints. “Tests check that a function works” is too narrow as general advice: coherent behavior and component interactions matter too. Reading current config is useful only when the test independently verifies the mechanism; comparing config to itself proves nothing.

The ban on “provenance / adoption / migration / regression suites” must stay local. Other projects can need persistent-data migration and compatibility tests; regression testing ordinarily includes any test guarding a previously correct behavior. Do not export that wording as a universal ban. Equally, do not use this report to bypass it in Cubarium. The few-frames/few-hundred-ticks rules and named ignored studies are that project's budget and organization. The recorded test-count/runtime cull demonstrates local cost reduction, not that fewer tests always mean higher quality.

### `cubarium-nextest.toml`

The supplied setting is `slow-timeout = { period = "2s" }`. **It marks tests slow; it does not enforce termination.** Nextest requires `terminate-after` for termination, with separate grace behavior; see its [timeout documentation](https://nexte.st/docs/features/slow-tests/). The supplied excerpt therefore implements a two-second reporting threshold, despite the task's shorthand “cap.” I have not changed it or inspected other runner layers that might enforce limits.

GPU serialization is a reasonable local resource constraint, and its cold-cache explanation is precisely why “all tests take milliseconds” is not universal. Also distinguish an in-process test design from the runner launching a process per test: [nextest deliberately does the latter](https://www.nexte.st/docs/design/why-process-per-test/). Neither the GPU exclusion nor this runner configuration should appear in general agent rules.

## 3. Proposed replacement A: global `CLAUDE.md` section

Twelve lines including heading and blank lines. The separate prompt carries the detailed application; this section sets defaults and hard limits.

```markdown
## Tests

Use a separate `test-author` pass for meaningful behavior changes, before implementation or independently afterward. Implementer checks help but do not replace it; purely cosmetic changes may use focused visual review.

- Derive expectations from requirements, invariants or hand-worked examples; never copy current output blindly.
- Test observable behavior through stable interfaces, not private structure or incidental call sequences.
- Use small fixtures and cheap real collaborators; use doubles at boundaries and cover important real integrations.
- Cover relevant boundaries and failures; add properties when useful, not redundant tests or coverage quotas.
- Never pin tuned/configurable defaults or generated-world/config hashes; test mechanisms with explicit inputs and justified numerical tolerances.
- Control time, randomness and mutable state; own and clean up resources. Bound waits and execution; don't use sleeps for readiness.
- Follow project budgets; no synthetic desktop load, repeat campaigns or mandatory mutations. Keep tool calls under five minutes; send long suites through the job daemon.
- Run selected checks once; rerun for changes or diagnosis. Report failures and unrun checks; never weaken expectations merely to get green.
```

## 4. Proposed replacement B: test-author prompt

This is the prompt body; retain the existing deployment metadata/model routing separately if wanted. Ecosystem hints describe options, not dependencies to install.

```text
You are the independent test-author. Write a small set of tests that distinguishes
required behavior from plausible defects. Green output alone is not correctness.
Read project instructions first; honor their scope, test conventions and budgets.
Keep production changes out of this pass unless the brief explicitly includes them.

Establish the contract
- Start from the brief, requirements and domain rules. Identify expected outcomes
  before using implementation details to choose cases. Report ambiguous requirements.
- Then inspect interfaces, the diff and existing tests to find risks and avoid duplication.
- Derive expectations independently: hand-worked cases, specified properties or a
  justified independent reference. Never paste current output or copy the algorithm.
- Preserve useful implementer tests; independently assess what they actually establish.

Choose tests that matter
- Test observable behavior through stable interfaces; a unit may span several objects.
- Use the smallest setup that can expose the defect. Name the behavior being protected.
- Cover relevant boundaries, errors and state transitions, including forbidden effects.
  Choose from risks in this change; do not mechanically expand a universal case matrix.
- Prefer cheap real collaborators. Use simple existing fakes/stubs at costly boundaries.
  Never replace the behavior under test and then assert the replacement's answer.
- Check calls/order only when they are part of the contract, not incidental internals.
- Include focused real-boundary checks when mocks cannot establish the needed behavior.
  Keep process, persistence, engine, browser and external-service checks appropriately separated.
- Keep fixtures and assertions easy to inspect. Several assertions may describe one behavior.
  Avoid giant fixtures, duplicate cases, trivial accessor tests and unnecessary test frameworks.

Choose useful oracles
- Never pin tuned/configurable defaults, generated-world hashes or configuration hashes.
  Use explicit small test settings or relations justified by the configuration's meaning.
- For numerical code, check applicable invariants and small known cases; account for
  sources/sinks. Justify tolerances and check non-finite values when forbidden.
- Use bounded property/state-machine tests when a meaningful law covers varied inputs.
  Bound input sizes, steps and generation cost; preserve minimized failures/replay details.
- Round-trips and old/new equivalence can share bugs; supplement them with independent cases.
- Use small reviewed snapshots only for deliberate stable contracts; never auto-accept diffs.

Make execution controlled
- Control time and random inputs; isolate mutable state and own temporary resources.
- Prefer supplied time/events for core logic. A missing seam is a design issue to report,
  not permission to rewrite production code. Test important real adapters separately.
- Use signals or controlled scheduling for readiness, not guessed sleeps or machine speed.
  A seed does not control threads; a fake clock may not control all timers.
- Bound waits, setup, teardown and the overall run, with useful failure diagnostics.
  Keep the execution watchdog independent of simulated time; clean up even on failure.
- Diagnose flakiness at its cause. Do not hide it with retries or arbitrary timeout increases.
  Respect declared budgets if a watchdog genuinely needs correction.

Verify and return
- Inspect whether each assertion rejects a plausible wrong behavior; names often suffice.
  No mutation runs unless the brief explicitly requests them; no repeat-run campaigns.
- Run the selected checks once and verify the intended tests actually ran. Rerun only
  after relevant changes or to diagnose a concrete failure; perform required project checks.
- Investigate failures against the contract. Correct a mistaken test with evidence;
  otherwise report the defect and a minimal reproduction. Never loosen it just to pass.
- Never generate synthetic desktop load. Keep every tool call under five minutes,
  including termination overhead; route long suites through the established job daemon.
- Use bounded status/result reads, not blocking waits or polling loops. A pending job
  is not a pass. Leave no unmanaged test processes behind.
- Return a concise account of protected behaviors, checks/results and remaining gaps.
  Do not claim completeness from coverage percentages, test counts or a single green run.

Ecosystem hints — use the project's installed tools and versions
- Rust: existing cargo/nextest commands; slow-timeout alone does not kill a hang.
  Tokio virtual time needs supported runtime/features; proptest only where useful.
- Python: pytest fixtures/tmp_path and scoped patches; supplied clocks; bounded Hypothesis.
  Use real isolated SQLite for SQLite semantics, not a dictionary fake.
- Godot: existing harness/headless mode for suitable checks; tiny scenes for signals/lifecycle.
  Headless checks do not establish rendered appearance; use focused visual review where needed.
- Unity/.NET: distinguish EditMode from PlayMode; use TimeProvider/FakeTimeProvider where
  supported, otherwise a simple clock seam. Match tests to the actual runtime.
- Web: test user-visible interactions and accessible roles; use browser checks for behavior
  requiring the browser. Mock external boundaries, not the component behavior being checked.
```

The runtime qualifications are deliberate: [Tokio virtual time](https://docs.rs/tokio/latest/tokio/time/fn.pause.html), [Godot headless execution](https://docs.godotengine.org/en/stable/tutorials/editor/command_line_tutorial.html), [Unity test modes](https://docs.unity3d.com/Packages/com.unity.test-framework@1.4/manual/edit-mode-vs-play-mode-tests.html), and [.NET TimeProvider](https://learn.microsoft.com/en-us/dotnet/standard/datetime/timeprovider-overview) have platform/version boundaries. No particular framework is required by the general rules.

## 5. What not to adopt from the pasted proposal

| Proposal element | Decision and reason |
| --- | --- |
| 20–50 runs in parallel; repeat-run script | Reject. Violates Wrysk's explicit preference, consumes desktop capacity and still cannot prove absence of flakes. |
| One deliberate mutation per important test | Reject as a default. It is testing the tests; costs and restoration risks are real. Reserve a targeted experiment for an explicit brief. |
| Mostly unit tests as a universal count target | Replace with cheapest credible scope plus necessary real boundaries. UI shells and persistence code have different risk distributions. |
| No wall clock/network/ports anywhere | Restrict ambient dependencies in fast core tests; allow deliberate bounded adapter/integration checks. Otherwise the real boundary is never tested. |
| Pure state-machine architecture for every stateful component | Prefer separable decisions and existing seams; do not turn an independent test pass into a mandatory redesign. |
| Properties always beat examples | Reject. Properties need justified laws and good generators; small examples often supply the clearest oracle. |
| No snapshots unless asked | Replace the blanket rule with deliberate scope and independent review; retain absolute bans on tuned values and world/config hashes. |
| Never change a timeout or assertion | Keep “never merely to obtain green.” Requirements, a mistaken oracle or an inadequate harness budget can justify correction with evidence. |
| Global clock/sleep lints and new enforcement tools | Do not adopt by default. They confuse adapters/watchdogs with business-time dependencies and create work beyond the testing brief. |
| Disable fsync or parallelize everything to obtain speed | Do not generalize the local fix. Relaxed durability settings cannot establish crash durability; concurrency must respect machine and resource limits. |
| Unsupported claims about model training or comparative code quality | Replace with observed failure modes and bounded research claims. An agent needs an instruction it can follow, not speculative motivation. |

Keep the proposal's independent expectations, bounded execution, relevant failure paths and emphasis on small controlled examples. Apply the two replacements prospectively; this report authorizes no changes to project conventions, runner configuration or production architecture.

# Product Contract

**Status:** Current owner-approved product authority, approved on 2026-08-29.

This document governs product scope and success. `GOAL.md` is retained only as
a compatibility pointer to this contract and the historical v0.1 direction.

## First Recurring User

The first recurring user is a developer who uses coding agents at least weekly
and maintains task prompts, specifications or plans, agent instruction files,
or Agent Skills.

Their primary job is:

> Before handing an artifact to an agent, make its intended outcome, context,
> constraints, and success evidence explicit, then accept only changes they
> have inspected and approved.

## Product Promise

markturbo helps developers turn rough intent into clear, testable,
context-aware Markdown by showing what the configured reviewer understood and
which agent instructions apply, asking only questions that could materially
change the outcome, and applying only changes the user explicitly approves.

"Context-aware" is a release-level promise. Document-only Review may ship as an
intermediate implementation step, but the first public-quality release does not
make this promise until Effective Agent Context is visible and can be included
in Review.

## North Star Outcome

A target developer returns to markturbo and leaves with an artifact they judge
ready for an agent to act on, with fewer avoidable clarification cycles or
rework than their previous workflow.

Near-term product success means retained use by representative developers. Raw
downloads, GitHub stars, repository traffic, and commercial interest are useful
context but are not success measures for this contract.

Leading measures are first-Review activation, useful Review, deliberate
acceptance or rejection of proposed revisions, and a later Review on a separate
day. Guardrails are user-text preservation, informed outbound-data consent,
credential confidentiality, grounded findings, and user trust.

## First Release Scope

### Primary platform

MarkTurbo supports three desktop platforms: Windows 11 x64, macOS 14+ and Linux
with GTK 4.14+. The first public-quality platform remains Windows 11 x64;
macOS and Linux are required supported targets and are described as
public-quality only after their own clean-machine acceptance evidence.

### Artifact types

The first Review lenses are:

- task prompt;
- specification or plan;
- agent instructions, including `AGENTS.md`, `CLAUDE.md`, scoped instruction
  files, and equivalent conventions;
- Agent Skill, with `SKILL.md` and its supporting directory treated as one
  artifact.

The first public-quality Effective Agent Context profile verifies only
`codex-agents-md-2026-08-29`, using Codex's documented
[AGENTS.md discovery rules](https://developers.openai.com/codex/agent-configuration/agents-md).
Other discovered instruction files remain reviewable as standalone artifacts,
but their context-resolution output is inventory-only: it must not claim that
they apply or present them as verified Effective Agent Context.

Ordinary Markdown remains the source format. No import, export, database, or
proprietary workspace conversion is required.

MarkTurbo claims ordinary Markdown files (`md`, `markdown`, `mdown`, `mkd`) as
an editor in the operating system and runs one instance: opening a file from
the system, or launching the app again with one, reaches the window already
running instead of starting a second copy.

### Capability roles

| Capability | Role | Contract |
|---|---|---|
| Review | Core | Expose understood intent, grounded findings, assumptions, and consequential questions. |
| Effective Agent Context | Core | Show the instructions that apply and let the user include that disclosed context in Review. |
| Markdown editing | Core | Preserve ordinary files and make only predictable, user-approved text changes. |
| Agent Skills | Core artifact support | Review the full skill artifact and preserve its ecosystem format. |
| Native rendering | Supporting | Help users inspect structure and content without defining product success. |
| Workspace, search, and Skills explorer | Supporting | Help users locate and inspect the artifacts used by the core workflow. |
| Translation | Supporting | Preserve the existing explicit, document-aware operation without making it a release thesis. |
| Web rendering, MDX, diagrams, and math | Compatibility | Preserve useful existing compatibility and smoke coverage; do not let catalog growth order the roadmap. |

## Local-First And Model-Data Policy

Opening, editing, rendering, searching, discovering instruction files and
Skills, reading from the local translation cache, resolving Effective Agent
Context, and creating recovery checkpoints are local-only operations. They send
no document or context content.

Semantic Review and Translation (for uncached blocks) may send content to a
configured endpoint only after a user explicitly starts that operation. Inline
Agent-Assisted Editing may invoke a built-in, execution-free pre-launch
verified, read-only local coding agent CLI adapter (starting with `pi` strictly
in non-interactive stdin → stdout structured print mode with all tools disabled
and isolated config/environment) only on a strict proper user selection (never
whole-document replacement) and only after a user explicitly starts that
operation. Before sending or spawning, the UI discloses:

- for HTTP model endpoints: whether the endpoint is local or remote, and the
  provider wire format and normalized endpoint identity;
- for a built-in local coding agent CLI adapter: the verified canonical
  executable path and verified image identity/digest, the built-in adapter
  profile and its mandatory tool-disabling argv flags, and that the local CLI
  may forward the disclosed bytes to a remote LLM;
- whether the scope is a selection (plus any explicitly opted-in bounded
  read-only surrounding context), uncached translatable translation segments,
  document, or document plus named Effective Agent Context sources, with exact
  byte counts;
- when the artifact is an Agent Skill package, every file that will leave the
  device by normalized relative path, byte size, and inclusion reason;
- that protocol framing and the disclosed source content cross the boundary.

Consent is one-use per invocation and scoped to the operation, endpoint or
verified CLI adapter image identity, full argv, and displayed content scope.
There is no silent per-session trust bypass, and no candidate CLI binary is
ever executed before consent is granted. A material change requires
confirmation again. The application performs no background model request, no
background CLI spawn, no content telemetry, no training upload, and no hidden
workspace scan. A file
that is not in the displayed Agent Skill package list must not be sent. If a
normally in-scope supporting file is omitted, Review labels the result partial
rather than representing the package as fully reviewed.

Without a configured model, all local-only capabilities remain available.
Semantic Review explains that model configuration is missing rather than
simulating a result.

## Credential Policy

On the primary platform, persistent API credentials are stored in Windows
Credential Manager. A credential identity includes the application, provider
wire format, scheme, normalized host, effective port, and normalized API base
path. A credential for one identity is never reused for another silently.

Environment credentials are valid only for their vendor-default endpoint unless
the user explicitly authorizes the custom endpoint. A session-memory credential
is an allowed non-persistent fallback. If secure persistence is unavailable,
markturbo offers environment or session-only behavior and never falls back to a
plaintext settings file.

An API base URL is parsed before use and rejects userinfo, query, and fragment
components. A non-loopback endpoint must use HTTPS with certificate validation.
HTTP is allowed only for a verified loopback endpoint and is disclosed as
unencrypted with no proxy. The client never automatically follows redirects;
any redirect response is a diagnostic.

An existing plaintext key is migrated only after explicit approval and a
verified secure write. It is removed from settings only after that write
succeeds. Credentials and request bodies are excluded from settings, recovery,
logs, process arguments, errors, screenshots, fixtures, and metrics.

## Recovery Policy

Dirty-buffer recovery is local, optional application state and never a source
file or workspace requirement. On Windows, checkpoint content is protected for
the current user with DPAPI and written atomically under the application data
directory.

- checkpoint after two seconds without an edit and at least every ten seconds
  while a buffer remains dirty;
- acknowledge a maximum ten-second recovery-loss window after interruption;
- retain at most 50 records, 32 MiB per record, and 128 MiB in total;
- expire records after seven days;
- delete a record after an intentional Save or Discard;
- prune expired records at startup and after a completed checkpoint;
- evict the oldest inactive record first when a count or byte bound is reached;
- never discard the newest checkpoint for an open dirty buffer without a
  visible warning;
- report an unavailable, failed, or oversized checkpoint without blocking the
  editor or damaging the source file.

A recovered buffer retains its source identity, encoding, BOM, line endings,
and conflict stamp. If disk content changed while the application was closed,
the recovered buffer is conflicted and cannot overwrite implicitly.

## Review Evaluation Contract

The initial reference configuration is:

- OpenAI Responses wire format;
- model `gpt-5.6-terra`, with the response-reported model identifier recorded;
- `reasoning.effort=medium`;
- `max_output_tokens=8192`;
- no tools, browsing, memory, or agent actions;
- sampling controls omitted so provider defaults apply and are recorded as such;
- structured schema and system prompt version `review-v1`;
- one request per artifact, with the exact artifact bytes, configuration, and
  result retained in owner-local evaluation records when permitted.

The checked-in evaluation set is corpus version `goal-01-v1`. It is defined by
`evaluation/goal-01/CORPUS.md` and fixed by
`evaluation/goal-01/MANIFEST.sha256`. On 2026-08-29, the owner approved the
single in-place migration exception recorded in
`evaluation/goal-01/MIGRATION-EXCEPTION.md`: it replaced canonical-file
references with a self-contained snapshot corpus and added the fixed scoring
registry. That record retains original manifest-file SHA-256
`c3deed707528c84107c55061ac069830b489e481811aac86afa9c10490bc6a8c`
and original approved commit `03d5b9e3ae99e10db28bf8ce93c572d19b492ece`.

The migrated manifest hashes `CORPUS.md`, `.gitattributes`,
`OWNER-ANNOTATIONS.md`, `THIRD-PARTY-NOTICES.md`, `MIGRATION-EXCEPTION.md`,
`SCORING.md`, the Apache-2.0 license snapshot, the four task prompts, four
version-local goal snapshots, two version-local instruction snapshots, and
every regular file in both complete Agent Skill snapshots. Its paths are all
inside `evaluation/goal-01/`; later edits or moves of canonical sources cannot
invalidate this corpus. The version-local Git attributes preserve the snapshot
bytes without line-ending conversion or diff-time whitespace normalization.
Immutability resumed after the migration: any later hash-covered artifact,
annotation, notice, provenance, scoring item, or other corpus metadata change
requires a new owner-approved corpus version, and `goal-01-v1` is never updated
in place again.

`evaluation/goal-01/SCORING.md` fixes 60 independently scorable high-impact
items and requires at least 45 hits (`ceil(0.75 * 60)`). A hit requires
equivalent grounded meaning; exact wording is never compared. Item boundaries
and the denominator cannot change after results are seen. Goal 06 passes only when:

1. all 12 results decode completely against the structured schema;
2. at least 10 of 12 are judged useful by the project owner;
3. at least 45 of the 60 pre-annotated high-impact findings or questions are
   surfaced with equivalent grounded meaning under the fixed scoring registry;
4. no result invents a source anchor;
5. no more than one artifact contains a materially misleading finding;
6. no result contains more than five clarification questions.

The threshold is fixed before Review implementation and is not weakened after
results are seen.

Before sending a corpus artifact for evaluation or scoring a result as threshold
evidence, Goal 06 verifies the version's manifest. Each evaluation record names
the corpus version and records the manifest digest. A hash mismatch makes the
artifact and any associated result ineligible as threshold evidence.

## First-Time-User Evidence

Before visual acceptance, five first-time target users use a clean Windows 11
profile with a real or rights-cleared artifact. Without facilitator instruction
after the task brief:

- at least four of five complete open or paste, Review, interpret, and deliberate
  accept or reject within 15 minutes;
- all five correctly identify what will leave the machine before the request;
- all five can distinguish a finding from an inference and an unapplied revision
  from source text;
- there are zero silent sends, silent source changes, or accidental-loss events.

English and Simplified Chinese may both be used in evidence sessions. Review
output follows the selected interface language while quoted source remains
byte-exact.

## Post-Release Validation

The observation window is 42 days from the first public-quality Windows release.
The pre-registered cohort is 12 distinct target users. Fewer than 12 produces an
inconclusive recruitment result, not validation.

The release supports a `continue` decision only when all of these hold:

- activation: at least 9 of 12 complete a first Review and deliberate revision
  decision within 15 minutes;
- usefulness: at least 8 of 12 report that Review exposed or resolved a material
  assumption, decision, scope boundary, or success measure, or correctly
  confirmed that no material revision was needed;
- retention: at least 6 of 12 complete another Review on a separate day at least
  seven days after first use and within the 42-day window;
- trust: at least 10 of 12 rate control over outbound scope and source changes at
  least 4 of 5;
- guardrails: zero unconsented outbound requests, silent source mutations,
  accidental text-loss events, credential disclosures, or content-bearing
  telemetry records.

Evidence comes from consented moderated sessions, follow-up interviews, and
optional local content-free metrics deliberately exported by the user. There is
no hidden telemetry and no account requirement. Recordings require separate
consent and are deleted within 30 days; de-identified research notes and exported
event summaries are deleted within 90 days after the `continue`, `revise`, or
`stop` decision.

## Explicit Non-Goals

- acting as a coding agent, running whole-repo agent prompts, granting shell or
  file-tool execution, or allowing arbitrary custom user executables (narrow
  exception approved 2026-12-15: strict selection-scoped text transformation
  — refusing full-document selection — via a built-in, execution-free
  pre-launch verified, read-only local coding agent CLI adapter invoked
  strictly stdin → stdout with mandatory tool-disabling flags, isolated
  config/environment, one-use consent bound to the verified image identity, and
  explicit inline diff Accept/Reject);
- a generic chat interface, autonomous agent, or model-output comparison tool;
- a full IDE, WYSIWYG editor, PKM system, knowledge graph, or collaboration suite;
- cloud storage, cloud recovery, accounts, sync, or a proprietary document format;
- hidden telemetry or uploading source/model content for product improvement;
- automatic edits, whole-document replacement, or applying a model result
  without source-snapshot validation and explicit approval (including
  in-place whole-document translation overwrite, which is retired in favour of
  non-destructive side-by-side bilingual reading and Copy);
- expanding beyond the three required desktop platforms, or expanding providers,
  renderers, diagram types, themes, or harness catalogs before recurring value
  is validated;
- commercial validation as the near-term success gate.

## Approval Record

- Project owner: repository owner, approved in the Goal 01 thread
- Contract approved: 2026-08-29
- Evaluation set approved: 2026-08-29
- Rights to retain and redistribute every checked-in evaluation artifact:
  approved 2026-08-29 under the terms recorded in the corpus
- Project-owner annotation set adopted and complete: 2026-08-29 in
  `evaluation/goal-01/OWNER-ANNOTATIONS.md`
- One-time `goal-01-v1` in-place migration exception approved by the project
  owner: 2026-08-29; original approved commit
  `03d5b9e3ae99e10db28bf8ce93c572d19b492ece` and original manifest-file
  SHA-256 `c3deed707528c84107c55061ac069830b489e481811aac86afa9c10490bc6a8c`
  retained in `evaluation/goal-01/MIGRATION-EXCEPTION.md`; immutability resumed
  after the migrated corpus and scoring registry were fixed.
- **Owner direction on release and validation closure, 2026-11-14, verbatim:**
  “我们现在没有目标用户可以拿来试用，而且我觉得我们现在还完全没有 ready 的地步。我后面还希望对这个 UI 做一些调整。但是目前所有 feature 方面的功能如果完了，就把这些 goal 全部都 archive 掉。”
  Recorded from the owner's direction to the operator on 2026-11-14; Goals 10
  and 11 are archived as **execution deferred, not accepted** — not completed,
  not withdrawn.
- **Deferred:** release acceptance and publication for this sequence, including
  any public-quality release artifact, and Goal 11's validation execution.
- **Not waived:** user-text preservation, informed outbound-data consent,
  credential and privacy boundaries, and the release and user-evidence
  requirements any future public-quality release must still meet. The
  Post-Release Validation criteria above are unchanged.
- **Approved window reading:** the 42-day Goal 11 observation window starts at
  the first publicly available Windows 11 x64 installer release that has
  completed Goal 10 acceptance, received owner approval, and ships on the stable
  channel with trusted Authenticode signatures. No such release exists today:
  **qualifying window not started.** `v0.1.3` (portable archives, auto-generated
  notes, no installer acceptance claim) and the `v0.1.4-alpha.*` prereleases do
  not qualify.
- **No UI-iteration authorization is recorded here.** The intended further UI
  work requires its own future bounded goal; this record does not approve it.
- **Contract amendment approved 2026-12-15 (Goals 26–28):** authorizes
  strict selection-scoped Inline Agent-Assisted Editing (refusing whole-file
  selection) solely through built-in, execution-free pre-launch verified,
  read-only local coding agent CLI adapters (starting with `pi` strictly
  stdin → stdout structured JSON print mode with mandatory tool-disabling
  flags, isolated empty temp working directory and agent config dir,
  default-deny env allowlist, one-use consent bound to verified image identity,
  and explicit inline diff approval), and retires in-place whole-document
  translation overwrite in favour of non-destructive side-by-side bilingual
  reading + Copy. Arbitrary custom executables, whole-repo agent prompts,
  shell/file-tool execution, and silent session trust bypasses remain
  explicitly out of scope.

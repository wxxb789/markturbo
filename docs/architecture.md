# Architecture

> **Migration status (2026-11-21):** `crates/mt-app` is now a Native Shell
> (nsh) Rust app on the native Win32/Direct2D, AppKit and GTK 4 backends.
> `mt-core` remains UI-framework-free. The GPUI-specific mechanisms below
> describe the v0.1 shell and are retained as history; current UI boundaries are
> the nsh modules under `crates/mt-app/src`.

## Current nsh shell

`crates/mt-app/src` is the live application boundary:

|Module|Responsibility|
|---|---|
|`app.rs`|Application root: startup, the checkpoint ticker and the disk-drain ticker, the main window's close request (routed to the unsaved-changes guard), and the shell, mounted once: layout breakpoints and the language are values it reads.|
|`ui/`|The Afterglow UI: `shell` (title row, sidebar, two-screen stage, overlay layer), `titlebar` (file name, view control, Review, settings menu), `rail` (sidebar and palette), `artifacts` (instruction/skill sidebar section), `reading` (full-screen reading exit chrome), `welcome`, `document`/`preview`, `context`, `review`/`glow`, `revision`, `consent`, `notices`, `settings`, and the `tokens`/`fonts`/`prims`/`motion` foundation.|
|`state.rs`|The `AppState` struct, its construction and the helpers several slices share. Slice-specific types live in their slice and are re-exported here; see the slice map below.|
|`state/`|One module per feature slice; see the slice map below.|
|`app_paths.rs`, `assets.rs`|Bundled sample materialization and embedded licenses/sample assets.|
|`web.rs`, `links.rs`, `i18n.rs`, `logging.rs`|HTML/CSP construction, preview link openings, localized strings and disclosures, log setup.|

### Slice map

Goal 23 organized the app by feature slice. Each slice keeps its state, UI, copy and tests together.

**Shape of a slice.** A slice owns its own state module under `state/`, its own UI module or modules under `ui/`, and its own tests in `state/tests/<slice>.rs` or the UI module's `#[cfg(test)]` block. The module headers own the details; this table is the index.

**How slices reach each other.** A slice uses another slice only through that slice's `AppState` methods, never through its fields. There are two exceptions:

- a field that `state.rs` shares across slices, such as `language`;
- the per-tab `TabSession` record that Tabs owns, where each slice writes only its own part. `state` reaches into `ui` only for the `ui::motion` timing tokens. `mt.py arch-metrics` checks the size and `state → ui` rules.

| Slice | State | UI | What the slice owns |
|---|---|---|---|
| Request lifecycle | `state/request.rs` | — | `Ticket` (latest-wins work), `RequestSlot` and `TicketSlot` (in-flight requests), and the one `PendingConsent` that a model request waits behind |
| Consent | `state/manifest.rs` | `ui/consent.rs`, `consent_hold.rs`, `consent_copy.rs` | The outbound manifest one card discloses, and the hold-to-send card with its charge and copy |
| Review | `state/review.rs` | `ui/review.rs`, `review_session.rs`, `review_copy.rs`, `glow.rs` | Preparing, disclosing, sending and reopening a Review; the field, its session, focus and copy; finding decorations |
| Revision | `state/revision.rs`, `revision_ledger.rs` | `ui/revision.rs` | The hunk decision stack, applying edits, and where every live hunk sits in the text |
| Inline agent edit | `state/agent_edit.rs` (core: `mt-core::agent_edit`) | `ui/agent_edit.rs` | One frozen selection-scoped request, the built-in read-only `pi` profile and its execution-free image trust, the contained subprocess run, and the single-span proposal with Accept/Reject |
| Bilingual translation | `state/translation.rs`, `state/bilingual.rs` (+ `bilingual/scroll.rs`) | `ui/bilingual.rs`, `ui/bilingual/pane.rs` | Cache-first block preparation, one request in flight app-wide, results bound to their origin tab and revision; the aligned reading panes, block-anchor scroll sync, Copy, and the local cache controls |
| Effective Agent Context | `state/context.rs` | `ui/context.rs` | Resolving, refreshing and closing the context panel |
| Instructions and skills | `state/artifacts.rs` | `ui/artifacts/` | Workspace and user-level instruction/skill discovery, the sidebar artifact section and the file switcher's artifact rows |
| Notices | `state/notices.rs`, `copy.rs`, `flow_copy.rs` | `ui/notices.rs`, `notices_status.rs`, `notices_conflict.rs` | Status line, Undo holds, usage notices, the recovery banner and the external-change conflict; one classifier for every model-call failure |
| Close and save guard | `state/guard.rs`, `guard_types.rs` | the guard card in `ui/notices.rs` | Conflict checks, reload, overwrite, Save As and quit |
| Tabs | `state/tabs.rs` | `ui/rail.rs` (open tabs), `ui/shell.rs` | The tab list and the one per-tab session record the slices share: Review, Revision, and the tab's own undo/redo history |
| Workspace | `state/workspace.rs`, `drop.rs` | `ui/rail.rs`, `welcome.rs`, `drop_screen.rs` | Opening folders and files, the tree, recents, search, and drops |
| Live disk | `state/disk.rs` | — | The `notify` watcher, the event drain, and external changes to a tab or the tree |
| Recovery | `state/recovery.rs` | the recovery banner in `ui/notices.rs` | Each tab's next checkpoint, restoring and discarding records |
| View and layers | `state/view.rs`, `layer.rs`, `focus.rs` | `ui/shell.rs`, `room.rs`, `document.rs`, `preview.rs` | The view track, panes and sidebar layout; one Escape layer stack; focus hand-off |
| Full-screen reading | `state/reading.rs` | `ui/reading.rs`, `ui/shell/stage.rs` | The distraction-free reading state, prior pane/sidebar and OS window-mode transitions, centered reading measure and exit chrome |
| Settings | `state/settings.rs` | `ui/settings.rs` | Settings, credentials, language and theme |

**Shared modules.** These belong to no single slice:

- `ui/tokens.rs`, `fonts.rs`, `prims.rs` and `motion.rs`: the design-system foundation. `prims::action` is the one action control.
- `ui/test_support.rs`: the test-only Headless helpers.

**mt-core.**

- **Recovery** is split into the following parts:
  - `recovery.rs`: the store, which keeps the lock order private;
  - `recovery/codec.rs`: on-disk formats;
  - `recovery/root.rs`: root acquisition and volume checks;
  - `recovery/schedule.rs`: pure checkpoint timing;
  - `recovery/waves.rs`: batch preparation waves.
- **Model requests** use one transport: `model/transport.rs` provides `PreparedModel`, `exchange` and `ExchangeError`.
- **Model-call errors** share one failure vocabulary, `model/call_error.rs` `ModelCallError`. Review, Revision and Translation each carry it in a single `Call` variant.

### Sidebar and document stage

The sidebar lists the workspace tree and open tabs outside the folder, plus an
"Open files not in the tree" group for any tab the tree does not represent yet
(a Save As whose scan has not landed, a file beyond the scan's depth). It
pushes the stage when expanded at 1040 px or more; below that it opens as an
overlay and leaves the stage anchored to the 44 px strip, and the divider is
not drawn (the dock keeps the legacy overlay geometry). `AppState` keeps the
saved push preference and the transient overlay state separate.

The workspace tree, the sidebar's instruction/skill artifact section and the
command palette are virtualized `nsh_core::element::list` elements in the
panel's and the line's own scroll views (`ListViewport::Parent`): each row is
built once per recycled cell and reads its entry through `Position`, so a
vault of thousands and a two-hundred-row palette keep only the rows near the
viewport mounted. The artifact section groups entries under `Project` and
`User` origin headers with harness attribution, and expands a skill to its
admitted `SKILL.md` supporting files. The palette lists artifact rows first
and filters by label, path and detail. The palette's keyboard highlight scrolls
its row into that window. Tabs, notices and the other bounded groups stay
`each` rows.

The source screen keeps its editor mounted by tab identity. The dock shows
the preview or the active Review, Revision, or Context surface. In document
views the shared ratio places the divider at Edit (1), Split (0.5), or
Preview (0); the view button and drag snapping both target these stops. The
track retargets from its drawn position, cuts when switching tabs, and uses
an opacity fade instead of sliding under reduced motion. Web compatibility
changes the preview renderer without adding a view stop, and the reading body
is keyed by tab and renderer so Split to Preview keeps one subtree (a WebView
does not reload). The recovery and conflict banners render on whichever screen
is visible, so their actions stay reachable in full Preview.

Full-screen reading (`shift+mod+R`, the title menu control, Escape, or the
stage's quiet exit control) hides the title row and the sidebar from layout
and dedicates the stage to the rendered Preview in a centered
`READING_MEASURE_W` column. Entering switches the visible pane to Preview
without changing the remembered preference and captures the prior pane and OS
window mode; exiting restores the exact prior pane, the remembered sidebar
state and the prior window mode when it was not already full screen. The
source editor stays mounted across the round trip, so caret, selection, scroll
position and undo history survive. The reading chrome also offers `Edit
this document` (`reading-edit`), which closes reading, shows Split, levels the
source editor at the source line its reading scroll fraction names
(`reading_progress`, the nearest estimate) and focuses it; `Mod+E` takes the
same path from reading. The reading surface enters with motion tokens (`ENTER_MS`, `READING_RISE_PX`) and under reduced
motion binds opacity only, crossfading over `REDUCED_CROSSFADE_MS`.

Undo, redo and preview rebuilding are owned per tab, not by the mounted
surfaces (`state/undo.rs`, `ui/preview/schedule.rs`). `Mod+Z`,
`Shift+Mod+Z` and `Mod+Y` are bound only while the source editor has the
keyboard and come after the focused component's own bindings, so they walk
the tab's bounded diff history (`mt_core::editing::EditHistory`) instead of
the editor's private stack; a save marks the clean position (undoing back to it
clears `tab.dirty`), and adopting a disk version resets the history. A live
Revision's decision stack takes `Mod+Z` first and hands it to the tab when the
ledger refuses a touched hunk. The preview parses once on mount, debounces
later edits for `PREVIEW_REBUILD_MS`, and drops a parse whose `TicketSlot`
ticket a newer request superseded; `tab.preview_rebuilds` is the test counter.

### Launch and file types

`launch.rs` owns what the app opens: `nsh.json` `fileTypes` (ordinary
Markdown, the extensions `mt_core::MARKDOWN_EXTENSIONS` names) and
`singleInstance`, compiled in with `include_str!` so the shipped
`AppOptions` and the nsh toolchain read one declaration. The first launch's
argument, a later launch's command line (`next_second_instance`) and the
files the system opens with the app (`next_open_files`) all go through
`open_launch_path`: a folder becomes the workspace; a file's folder becomes
it without its own success notice (the document's notice, opened or failed,
is the one that stands) and the file opens, activating the tab already
showing it. Windows and Linux report a launch's file argument on both
channels, so a command line opens only what the file channel will not
(`open_launch_argument`): a folder, a missing path, a type the app does not
declare. macOS never forwards a command-line file (its runner has no file
types; files come from the bundle the system launched), so there the
argument is the channel that opens it. The first launch's command line is
parsed by the same `launch::launch_path` rule as a later launch's;
`MARKTURBO_OPEN` is a host's own override and bypasses that channel check. A
launch brings the declared window forward — `show`, which restores it when
minimized, then `focus` — and the platform's `reopen` does the same.

### Optional local usage counters

`mt-core::usage` owns the closed event vocabulary, day bucketing, aggregate
serialization and retention. Recording defaults off. Settings explicitly saves
the `usage-metrics-enabled` consent field; ordinary saves preserve the latest
consent. Each recording and retention-maintenance write rechecks persisted
consent under the existing settings-write lock and fails closed for absent,
unreadable or malformed settings. Disabling also stops the current session even
if saving that preference fails, with a visible warning.

The only store is `runtime_paths::data_dir()/usage.json`, including the existing
absolute `MARKTURBO_DATA_DIR` override. Schema version 1 has `schema_version` and
`days`, keyed by integer UTC days since 1970-01-01. Daily values contain closed
`events` counts, `review_started` scope/lens counts, `review_durations` bucket
counts, and `accepted_hunks`/`rejected_hunks` totals. Existing
`ArtifactLens::infer_from_path` classification is reduced to its category before
recording; names and paths never enter the store. Review duration means request
dispatch to successful result, in under-1, 1–5, 5–15 or 15+-minute buckets.

The live nsh transitions count the first opted-in launch present in the retained
aggregate, file opens, clipboard pastes, Review starts/completions, submitted
clarification answers, final revision hunk decisions, applied revisions,
successful saves, provider/credential failures, blocked stale applications and
recovery restores. Revision's Copy does not record an artifact copy, and the
shell has no explicit clarification defer/reject action, so those vocabulary
entries are not emitted. Blank answers
are not inferred to be deliberate deferrals. The counters contain no source,
answers, proposed/model text, filenames, paths, endpoint identities, credentials,
user/install identity or precise timestamps; they cannot establish activation
timing or reported usefulness/trust without the separately consented research.

Load/save removes days older than 180 days (the exact 180-day boundary remains)
and future days. Disabled inspection/export prunes only in memory and never
rewrites the store. Settings shows a localized summary, per-day inspection,
retention disclosure, enable/disable, Export and Clear. Explicit export uses the
Save As picker and adds only build-time `app_version`; it refuses an existing
destination and never uploads. Clear deletes the aggregate and reserved
`.markturbo-usage-<alphanumeric>.tmp` store-staging files, not unrelated files,
consent or exported copies. The next store save also removes leftover staging
files before atomically publishing the aggregate.

Accepted inherited limits: the settings-write lock is cross-process on Windows
but process-local on compatibility-only macOS/Linux, so their cross-process
consent/update race remains. Consent persistence uses the existing non-atomic
settings writer: a power loss can restore a prior preference; malformed or
missing settings still disable collection. These counters do not extend either
mechanism. The release privacy scanner already covers all tracked/untracked
source files, and the unconditional core usage tests run with the workspace
privacy/release test gates; there is no per-module scan allowlist to update.

The sections below describe the retired GPUI implementation and remain as
history for the headless boundaries that `mt-core` still owns.

The boundaries chosen for v0.1, and why. This records the architecture work
requested by the [historical v0.1 product direction](history/v0.1-product-direction.md),
after inspecting upstream source rather than relying on assumptions. Current
product scope is governed by the [Product Contract](../PRODUCT.md).

## The hard boundary and workflow map

`mt-app` depends on `mt-core`, never the reverse. `mt-core` has **no GPUI or
WebView dependency**; headless filesystem, Windows secure storage, rendering,
and optional provider transport belong there even when platform-specific.
`mt-app` owns window/entity lifetime, GPUI globals, theme and localized UI,
WebView presentation, and embedded UI/sample assets. Its settings and credential
globals adapt headless core data without duplicating persistence or consent
policy. There is no `traits/`, `services/`, or dependency-injection layer.

Modules follow the workflow a caller needs, not technical tiers:

```text
mt-core (GPUI-free)
  document/{doc,block,doctype,frontmatter,outline,io,lifecycle}
  document/io/commit
              source, spans, lossless load/save, guarded write commit,
              conflict and close decisions
  workspace/{tree,walk,search,watcher,tabs,history}
              folder discovery, external changes, navigation state
  agent_artifacts/{skill,harness,instruction,package}
  agent_artifacts/package/source
              discovery and identity-bound acquisition of exact frozen
              Agent Skill Review inputs
  review/{provider,revision} + review/provider/revision
  translate/{provider,bilingual,cache} + model/endpoint + model
              validation, approved edits, frozen disclosure, endpoint
              identity, one-use authorization and transport
  rendering   diagram/math registry and embedded KaTeX faces
  credentials + settings + recovery + runtime_paths
              secure storage, user configuration, encrypted checkpoints
       ▲
       │ mt-app depends on mt-core
mt-app (GPUI)
  views/{workspace,document,explorer,harness,search,settings_page}
  views/workspace/{review,recovery,history,web_surface}
              Review/Revision, startup/checkpoint/retirement coordination,
              navigation and OS WebView
  views/document/preview   derived native and Web preview cache
  web + theme + i18n + assets + startup + main
              HTML/WebView presentation, UI resources and application lifetime
```

`mt-core` uses no provider transport by default; `mt-app` enables its
`model-transport` feature for the shipping build. CLI/evaluation tools can use
the core without linking GPUI. `document`, `workspace`, and `agent_artifacts`
expose the behavior their callers need through one-way interfaces; the GPUI
views decide when to invoke them and render their results. In particular,
`Tabs<T>` and `History` keep their state invariants in core, while tab elements
and navigation buttons stay in app.

In the nsh app, `AppState` owns the Review to Approved Revision interaction
state: the captured result and source identity, the pending consent, answer
bindings and the live proposal. Core `review::provider` binds frozen requests
to disclosure and one-use consent, while its private Revision implementation
validates provider coverage and proposed edits. Each Revision request carries
the ticket minted when it was sent. Cancel, or resetting the Review, cancels
the pending transport and supersedes that ticket. A result under a superseded
ticket cannot change the field or busy flag. Cancel alone
keeps the original Review and its answers. A validated proposal is placed over
the reviewed tab by a `RevisionLedger` (`state/revision_ledger.rs`); nothing is
written until the user decides. Each Accept writes that change's replacement
into the tab's text at once. A Reject after an Accept writes the reviewed bytes
back exactly. `Ctrl+Z` returns the last-decided change, with its text, to the
state it had before that decision. The ledger follows user edits between
decisions: hunks wholly before or after the edited span move, while a hunk the
edit touched loses its place and can be neither accepted ("Can't apply — this
part changed") nor, once accepted, taken back. Every write also checks that the
bytes at the hunk's place are the ones it expects, so a refusal leaves the
text untouched. The Web preview applies the same document isolation policy
after a Revision as it does on open. `Done` discards the ledger, keeps the
decisions as written, and reports undecided hunks as not applied; `Copy` reads
the tab's current text without changing it. Nothing is saved. The paragraphs
below describe the retired GPUI flow and remain as history.

An inline agent edit reuses that ledger for one span. `mt-core::agent_edit`
owns the boundary: a frozen `AgentEditRequest` refuses empty and whole-document
selections, the built-in `pi v1.10.0` profile supplies a hard-coded read-only
flag set enforced by an exact argv allowlist (unknown, extra or repeated
switches are refused) and an isolated scratch tree, and the candidate image is verified
without executing it — canonical path, shell-shim and workspace refusals, a
share-locked handle hash checked against the built-in release manifest, and
the platform image binding (a frozen Win32 namespace of
`FILE_LIST_DIRECTORY` ancestor handles plus a 128-bit `FileIdInfo` leaf
identity, rechecked immediately before `CreateProcessW`, with a non-breakaway
Job Object, or a sealed Linux `memfd` executed from its opened descriptor with
`O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`). The request travels on stdin as JSON, never
in argv; stdout is read incrementally under caps and parsed through the
terminal `agent_settled` event, and only an assistant `message_end` whose
`message.stopReason` is `stop` yields a replacement. `state/agent_edit.rs`
validates the selection synchronously and moves image discovery, hashing,
scratch creation and argv verification onto a worker task under a superseding
ticket; the one-use consent card discloses the verified image, full argv,
model and endpoint, and the CLI itself runs off the UI thread. It rechecks the
frozen snapshot and disk stamp both when the proposal arrives and again when
Accept is pressed (any intervening edit, not only one inside the selection,
refuses), and presents a single-span
`RevisionProposal`; Accept writes only those bytes through the ledger and one
ordinary undo step, Reject writes nothing. The shipped manifest lists only
upstream-verified, conformance-tested release digests (currently `pi v1.10.0`
Windows x64, SHA-256
`84d431913f858e8493d77455da540ab5dda8a95b27e1db65cf8cf28b6b64b35c`, verified
against `earendil-works/pi` release `v1.10.0` `pi-windows-x64.zip` /
`SHA256SUMS` and `crates/mt-core/tests/agent_edit_conformance.rs`); any
unlisted binary digest on any platform still fails closed as
`ImageNotApproved` rather than trusting an install location. The inline field's
open state and notice are
per-tab, and Escape follows the room's one layer stack for preparation, run,
proposal and bar close.

The app's `workspace::recovery::RecoveryFlow` is the single owner of the
optional store handle, startup identity and scan readiness, the per-document
checkpoint schedule and cancellation attempts, the one physical worker,
content-specific warning, and exact durable retirement owners/queued intents. It
arbitrates late completions against the current edit identity and reschedules
work without overriding a newer warning. The same workflow handles Save and
Discard retirement and resumes delayed close only after its exact durable
ticket is established. Workspace retains the generic Save/Discard/Cancel
decision, action-scoped collected recovery keys, picker, and window lifetime:
it rechecks editor snapshots and newly authored answers before destructive
execution. The recovery module owns the retirement protocol and continuation,
not the lifecycle decision. ReviewFlow supplies typed answer-recovery
observations; neither flow owns another copy of those
answers or of the core store's generation and marker rules.

Two independent buffers can name the same source path: a still-undisposed
recovered snapshot and a newer live editor incarnation. Recovery keeps their
opaque checkpoint keys distinct, preserving each text and answer binding until
its own Save/Discard decision, subject to the existing retention limits and
visible storage failures. `TabIdentity::Recovered(key)` does not claim the
ordinary file tab's path for deduplication, but its `DocumentView` retains the
source path, stamp, encoding and conflict checks. A recovered-only tab is
visibly identified; an ambiguous startup result cannot overwrite a newly
Save-As-written clean buffer. Search keeps the displayed path separate from
its navigation target: file results use the ordinary path, while recovered
in-memory results carry the still-open `DocumentId` and never reopen that path
after the tab closes. Path-only history does not invent a visit to another
buffer's source.

Private core modules earn their interfaces by retaining whole rules, not by
moving tests: `document::io::commit` implements the shared guarded Save and
Save As transaction after encoding/staging; the parent retains loaded-source
identity and authorization. `agent_artifacts::package::source` acquires and
revalidates files using the load-time `SkillOrigin`; package assembly owns the
frozen inventory and omission disclosure. `model::endpoint` canonicalizes
endpoint/credential identity for Review and Translation; `model` retains
outbound scope and one-use consent. None introduces another source of truth.

### Large first-party source disposition

This is a responsibility audit, not a file-size target. A private module is
useful only when removing it would spread a real rule back across its callers.

| Source before | Responsibility after | Why this seam, or why keep it together |
| --- | --- | --- |
| `views/workspace.rs`: open tabs, first-use Welcome, Review/Revision, recovery, lifecycle, presentation | `Workspace` keeps tabs, document events, target routing, shared Save As picker and destructive decision; `workspace/welcome.rs` owns Welcome presentation, entry-time availability and recent-target interaction; `workspace/review.rs` owns Review through Approved Revision, `workspace/recovery.rs` owns startup/checkpoint/retirement and close continuation | A user action can now be traced through Welcome availability and rechecked target opening, frozen Review request through explicit Apply, or the protected Recovery edit through exact durable retirement. Moving only helpers or tests would leave those rules split across callbacks. |
| `views/document.rs`: editor, source lifetime, save, native/Web projection | `DocumentView` keeps source/edit/Save and approved Apply; `document/preview.rs` owns derived preview cache, failure and refresh transitions | Rebuilding the Web payload and retaining its failed revision vary independently of the source identity; a preview never authorizes an edit or source reload. |
| `document/io.rs`: load/identity, encoding, Save/Save As, platform commit | `io.rs` retains load, source/Skill origin, authorization, encoding and staging; private `io/commit.rs` owns the shared guarded transaction through verification/rollback | Both Save and Save As require the same final race checks and platform-specific commit; splitting the source identity contract itself would create a second authority. |
| `agent_artifacts/package.rs`: frozen package and authenticated directory acquisition | `package.rs` keeps scope, omission disclosure and anchors; private `package/source.rs` owns origin-bound enumeration and byte reads | No caller can safely reconstruct a Skill root from a path. Deleting acquisition would spread no-follow/identity checks across package construction and navigation. |
| `review/provider.rs`: shared provider preparation and both operations | `provider.rs` keeps shared endpoint/credential preparation and Review; private `provider/revision.rs` owns answer binding, Revision disclosure, schema, execution and strict coverage decoding | Revision has its own user-approved change contract; its provider rules change together while consuming the already validated Review, not a duplicate provider configuration. |
| `model.rs`: endpoint and consent/scope policy | `model.rs` keeps public types, exact outbound scopes and one-use authorization; private `model/endpoint.rs` owns parsing and canonical endpoint/credential identity | Review and Translation reuse one endpoint interpretation. Splitting consent from its scope or duplicating endpoint checks would weaken the disclosure guarantee. |
| `recovery.rs`: encrypted records, generations, scheduling and durable retirement | `recovery.rs` stays the one store and keeps the lock order. The parts that take no store lock moved into private modules: `recovery/codec.rs` (on-disk formats), `root.rs` (root acquisition), `schedule.rs` (pure timing) and `waves.rs` (batch preparation) — Goal 23 A12 | Checkpoint, eviction, marker retirement and crash reconciliation share the capability, marker and mutation locks. They stay in the store, so the lock order and the durable linearization point stay private. Only the parts that take none of those locks moved out. |
| `review.rs`: immutable source and package requests, anchors, output validation | Retain one provider-independent Review contract | Request validation and grounded quote-to-anchor resolution share the frozen source/selection/package identity. A separate package validator would force both sides to coordinate the same error and scope rules. |
| `i18n.rs`: typed interface strings | One cross-surface catalog, with each slice's own copy beside its slice | `i18n::Key`'s exhaustive per-language tables make a missing translation a compile error for the strings several surfaces share; a slice whose copy is its own keeps it beside the slice — the UI modules' exhaustive `S` tables and `state/flow_copy.rs`'s typed keys do the same, and `state/copy.rs` writes its few strings as bilingual functions. |
| `bin/markturbo-goal07-evaluate.rs`: offline Review/Revision capture evaluation | Retain the single capture-to-content-free-receipt command | Input path safety, source/proposal binding and receipt creation are one evaluation contract, not reusable UI workflows. |
| `translate/provider.rs`, `views/model_settings.rs`, `views/web.rs`, `bin/markturbo-goal06-evaluate.rs`: Translation transport, credential settings UI, isolated Web projection and owner-operated corpus evaluation respectively | Retain their separate owners | Translation freezes endpoint/credential and consent for one operation; the settings view adapts secure vault state without owning policy; Web rendering applies one sandbox/CSP contract; the evaluator binds a fixed corpus to explicit send authorization. Splitting these smaller seams would make their callers reassemble privacy or source-identity rules. |
| `views/workspace/web_surface.rs`, `agent_artifacts/skill.rs`, `credentials.rs`, `rendering/mod.rs`: OS WebView lease, Skill discovery, vault transaction and renderer registry respectively | Retain their existing owners | Each has one shared state/identity or registry invariant; splitting its platform helpers would make callers reconstruct that invariant. These near-threshold sources were checked as well as the larger files. |

### Tooling, native acceptance, and test ownership

`.harness/mt.py` is the one command entry point. `markturbo_tools/cli.py`
dispatches canonical subcommands; `checks.py` owns the explicit portable test
list and validation tiers. Native acceptance is never found by test discovery:
`native/runtime.py` owns the shared primitives (errors, evidence writing and
validation, metrics, hashing and file helpers, and the `RunOutcome` value a
goal run or suite reduces its result to). Behind `native/win32.py`'s clipboard
and platform interface, `win32_desktop.py` owns session, window and input
operations and `win32_job.py` owns suspended launch and Job Object teardown.
The `native/app.py` page object owns launch and MarkTurbo workflows over the
UIA queries and actions in `app_uia.py`; `native/lifecycle.py` owns hash-bound
case execution and strict process close. Each goal retains its own scenario,
privacy, evidence, and failure policies. Goal 07 keeps edit replay and exact
observation expectations with the scenario. Its sandbox fixture and sampling
(`goal07_fixture.py`), evidence schema and scans (`goal07_evidence.py`), and
deterministic loopback protocol (`goal07_provider.py`) have separate owners.
The per-run request count comes from recorded case observations, not a
process-global evidence object.

Each native launch joins its own non-breakaway Windows Job Object before its
suspended primary thread resumes. Teardown waits for the private completion
port's active-process-zero notification, including when the parent has already
exited. A missing notification fails closed: neither the final artifact scan
nor isolation removal may infer browser quiescence from parent exit alone.

`evaluation/corpus.py` verifies the immutable corpus that Goal 06 and Goal 07
share. `evaluation/evidence.py` records and validates Goal 06 owner judgments;
`revision_evaluation/` binds Goal 07 registry, machine and native receipts to
owner judgments. `goal04/` owns build/evidence policy, and
`probe/` owns Windows measurement and process observations. Their output
contracts and failure paths differ. Reused A-B-B-A scheduling and paired
comparison arithmetic live in `metrics.py`; callers retain their averaging,
validation and error contracts. A second Goal 04 forwarding scheduler is
unnecessary. Icon generation, performance fixture generation, recovery capacity measurement and
privacy scanning remain separate utilities because they do not share that
policy. Shell scripts shipped inside sample/Skill fixtures are artifact content,
not an alternative development harness; CI/release workflow commands remain
specific to their jobs.

Tests follow their owner rather than one common runner: core unit tests stay
beside GPUI-free invariants; Workspace Welcome headless interaction tests live
in `workspace/tests/welcome.rs` and reuse the Workspace fixtures; DocumentView
Apply/undo tests share file-backed setup but retain separate source and
failure assertions. App/core integration tests retain real fixture and
discovery coverage, while machine-dependent cost diagnostics stay ignored.
Python fake-UIA/provider tests in `.harness/tests/` prove harness selection,
ordering, privacy and evidence contracts, not the shipped GUI. GPUI Kit tests
prove rendered element events and app state but not the OS clipboard, native
dialogs, IME, WebView2 or DPAPI. Only full native runs on an eligible Windows
desktop with the final executable hash establish those OS boundaries. Source
preflight for Goal 03 checks both the Workspace shell and its production Welcome
module; spelling or source scans alone cannot replace UI observations.
The [test ablation report](test-ablation.md) records the measured removals,
stronger replacement detectors, and counterexamples that required retention.

## Why these boundaries

### Document engine, not document widget

GPUI widgets are not the source of document semantics. `Document` owns the
source text and everything derived from it; views read it. The single mutation
path is `set_source`, so derived state cannot drift from the text.

Every derived structure carries byte spans back into the original source. That
is what makes "open and preview never modify the file" a property rather than a
hope, and what lets translation reassemble a document losslessly.

### One model, both renderers

The native path and the WebView path both consume the same `Document`. Neither
re-parses independently. `both_render_paths_agree_on_document_structure` asserts
this: if they diverged into parallel models, that test fails.

Native is the fast path. WebView is the compatibility path. Feature parity is
explicitly not a goal, and Markdown never round-trips through the WebView.

### Renderer registry, not special cases

`BlockRenderer` is looked up by `Block::renderer_id()`. Adding Graphviz means:
implement the trait in `mt_core::rendering`, register it, and add the fence
language to `DiagramKind::from_lang`. The document parser and GPUI views stay
untouched; the registry dispatch test exercises that interface.

Availability is part of the trait, so a renderer needing an external binary
reports its absence as an actionable install hint rather than a mysterious
failure — and the document architecture stays uninfected by that dependency.

### Diagnostics, not errors

Nothing in the pipeline returns `Result` to the UI for content problems. A
malformed frontmatter, an invalid Mermaid diagram, unparseable MDX — all become
`Diagnostic` values attached to the document or block, with the original source
preserved. A broken file always opens and can always be repaired in the editor.

Third-party renderers run inside `catch_unwind`: a panic in a dependency becomes
a diagnostic, not a lost session.

## Key decisions

### gpui-component provides more than expected

Inspecting upstream source first, as the historical v0.1 brief required, changed
the plan substantially.
`gpui-component` already ships:

- `MarkdownExtensions` — a block parser/renderer registry with an MDX parse
  mode. The renderer registry requested by the historical brief at the *view* layer already
  exists upstream; this codebase supplies the block *backends* and lets
  `TextView` dispatch.
- `EditorState` / `Editor` — a rope-backed code editor with tree-sitter
  highlighting, undo/redo, and search already keybound. No editor was written.
- `TreeState` / `tree()` — virtualized tree. The explorer supplies items.
- `TabBar`, `h_resizable`, `TitleBar`, `ListItem`, theming.
- `gpui-wry` — a WebView element (Windows and macOS).

`mt-app` supplies the GPUI window, controls, WebView presentation, and
UI-specific adapters. `mt-core` owns the document semantics, diagram backends,
filesystem safety, Review/Revision and Translation operations behind those views.

### Pure-Rust renderers where they exist

Verified against crates.io rather than assumed:

| Technology | Choice | Note |
|---|---|---|
| Mermaid | `mermaid-svg` 0.7 | Pure Rust, 23 diagram types |
| D2 | `d2-little` 0.7.1-1 | Pure Rust including layout. The version needs the exact prerelease tag; 0.7.2/0.7.3 are yanked |
| Math | `ratex-parser` / `-layout` / `-types` / `-font` 0.1.14 | Pure Rust, no JS engine. The SVG is emitted here rather than by `ratex-svg` — see below |
| PlantUML | `plantuml` CLI | `plantuml-little` depends on `graphviz-anywhere`, which *fails at build time* on Windows. Rejected |

Rejected for math: `latex2mathml` (abandoned 2020), `pulldown-latex`, `Temml`
and `math-core` (all MathML only — resvg drops every non-SVG-namespaced element
at `usvg/parser/svgtree/parse.rs:139`, so the native path would show nothing),
`mathjax_svg` 3.2 (embeds V8), ReX (69/90 on a KaTeX corpus against RaTeX's
89/90, and unpublished).

### Math: RaTeX, minus its SVG emitter

`ratex-svg` is the obvious dependency and is deliberately absent. The only way
to get `<path>` rather than `<text>` out of it is its `standalone` feature, and
`standalone` reaches `ratex-unicode-font` through two independent edges — a
direct optional dependency, and a non-optional dependency of
`ratex-font-loader`. No feature combination avoids it.

That crate does three things this application cannot accept: it prints with
`eprintln!` past the `log` crate, so `RUST_LOG` cannot filter it; it hardcodes
five distro-specific font paths, which is how a font loader works on the
author's machine and nowhere else; and it reads a system CJK font it never
frees — measured 4.5MB to 52.0MB resident on the first CJK glyph, retained for
the process.

Emitting the SVG in `renderer.rs` instead is about 250 lines and removes all
three at the source. Measured after: 4.34MB at startup, 4.55MB after a thousand
formulas, zero lines on stderr, and no platform font path in the binary.

The emitter writes `<path>` for every glyph a KaTeX face covers — which is all
of mathematics — and falls through to `<text>` for the rest, meaning CJK inside
`\text` and emoji. Those resolve against the font database gpui already
populates from the system, so the two render paths keep sharing one SVG string.

Every fill is `currentColor` unless `\textcolor` or `\color` said otherwise,
which is what lets one rendered formula serve twelve themes and follow the OS
light/dark switch without re-rendering.

**The release executable embeds its resources.** The nineteen KaTeX faces and
bundled sample are compiled into `MarkTurbo.exe`, which the Windows installer
packages. Source files remain under `fonts/katex/` and `sample/` for
reproducible builds, licensing, and development. A release runtime must not
depend on a sibling fonts directory or workspace checkout. PlantUML remains the
one optional external renderer and reports `Missing` with an install hint.

**`ratex-parser` is vendored under a `[patch.crates-io]`**, carrying one
25-line clamp. `\begin{alignat}{N}` allocates `N * 2` 64-byte values with no
bound, so a 45-byte document requests 68GB and dies with an allocation abort —
the one failure class the `catch_unwind` in `RendererRegistry::render` cannot
contain. The clamp has to live inside the parser because it macro-expands before
reading the argument: `\begin {alignat}{1e9}` with a space, a comment between
the two, `\def\N{1000000000}...{\N}` and a macro-supplied environment name all
defeat a guard written over the source text. See
`vendor/ratex-parser/README.markturbo.md`.

### MDX: structural rendering

`markdown-rs` parses JSX elements, ESM statements and expressions so the
document engine can build an outline and preserve source without evaluating
them. The Web preview still renders MDX components as placeholders; it does
not bundle an MDX compiler or runtime.

### Web preview isolation

Markdown, MDX and HTML use the same path. The app supplies a base-free HTML
string for a static host. It contains one full-viewport iframe with only
`sandbox="allow-scripts"`, and the author document occupies its escaped
`srcdoc` attribute. One inline host script relays only strings sent by that
frame's window to the app's bridge (`window.nsh.postMessage`); the app reads
those messages as link activations and nothing else.

The document head starts with
`default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:`.
An HTML document retains its shell and styles; its own CSP may only add
restrictions. Script execution follows each source grammar for fidelity:
Markdown runs only scripts CommonMark keeps as raw HTML (a type-1 HTML block,
which may span blank lines, or an inline `<script>` in a paragraph without a
blank line), while MDX runs scripts only when the source parses as MDX; otherwise
the grammar renders or diagnoses it normally. Remote scripts, file resources
and relative assets do not load. The sandbox blocks popups,
forms and top-level navigation, and the host's additional `frame-src 'self'`
directive restricts the frame from navigating to external resources. Source
checks verify the generated policy, not WebView runtime enforcement.

Every frame sets `x-dns-prefetch-control` to `off` and runs a prelude before
author code that removes WebRTC entry points from its window and prototype
chain. The frame policy admits no nested-frame or worker source: there is no
permitted URL in the applicable CSP fallback directives. Non-elevated
Windows also sets the process-level WebView2 network switch; elevated Windows,
macOS (WKWebView) and Linux (WebKitGTK) run the same preview with only the in-page
layers. Those modes depend on the engine honoring the in-page restrictions,
including the DNS-prefetch opt-out; they have no independent process-level
backstop for browser network activity. The app makes document `<link>` elements
inert before loading the frame. On macOS, Linux, and elevated Windows, a
script-inserted resource hint can still trigger a connection attempt. The owner
accepts this residual risk. Runtime verification remains pending.

The capture-phase click and submit guard covers document links and forms,
including links exposed in the event path from open shadow roots. An
activation of an `http:`, `https:` or `mailto:` link cancels the navigation
and sends only the URL through the host relay; the app parses it with the
`url` crate, opens it through nsh's `open_url` (the OS default handler, no
shell), and limits the opens to one per 500 ms. Every other scheme and
relative URL sends nothing. The message is one-way: the app never loads the
message URL in the WebView, and a message that is not one of the three
schemes does nothing. The owner accepts the residual risk that a document
script can forge an activation and make the browser open a URL. The
Navigation API is not used in the opaque-origin frame. A link inside a closed
shadow root is treated like other script-driven navigation: the browser may
replace the frame with its block page, which the next document update replaces.

PlantUML runs outside the browser policy with `PLANTUML_SECURITY_PROFILE=SANDBOX`.
A PlantUML launcher that sets its own security profile overrides ours.

On Windows, the WebView worker requests an InPrivate profile and checks the
created profile's actual mode through WebView2 before reporting ready or
accepting document navigation. An unavailable interface, query error or
non-private profile fails Web preview initialization rather than falling back
to persistent browsing. Native source editing remains available.

This changes new browser sessions, not historical data retention. The existing
application-owned WebView2 data directory stays in place; the application does
not delete or relocate older profiles. A clean isolated native privacy scan
cannot establish that an existing user's profile contains no earlier content.

### Save safety

The filesystem is the source of truth, and agents write to it concurrently. A
loaded file has a `FileStamp`; before a normal Save, the current named object
is opened and its metadata, bytes, and SHA-256 are collected from that same
handle. This detects a changed document even when its mtime and length happen
to match the loaded version. Windows also records the file object ID, so a
delete-and-recreate at the same path is a conflict even if the replacement has
the same bytes and timestamps. A mismatch refuses the normal Save and the user
chooses reload, overwrite, recreation, conversion, or Save As as the case
requires.

Save As has a separate two-step authorization. The first filesystem operation
is create-only and refuses every existing directory entry, including a symbolic
link. Only an explicit **Replace** decision calls the overwrite path, which
captures and rechecks the selected destination before commit. Cancelling either
the picker or Replace leaves the editor and destination byte-identical. A
successful Save As consumes the single verified `LoadedFile` returned by the
filesystem layer, migrates tab and recovery identity to the new path, and
invalidates asynchronous results that still belong to the old source.

Those choices are explicit capabilities, not independent `bool` flags. A
`SaveAuthorization` begins as a normal Save; an overwrite captures the exact
current `FileStamp` of the resolved destination, and a missing-file decision
records permission to recreate only a currently absent regular file. UTF-8
conversion composes with either source decision without replacing it. Before
commit the save rechecks that exact expected stamp, or that the approved path
is still absent. Therefore a later external writer, or a path that reappears
after a recreation decision, becomes a new conflict rather than inheriting an
earlier answer. The document keeps that authorization only until an edit,
successful save, source-identity change, or new conflict resets it.

The replacement output is staged in a randomly named sibling file, synced, and
then installed with guarded `ReplaceFileW` handling on Windows. The backup is
verified against the expected outgoing object before the replacement is
accepted. If a race cannot be proved safe, the editor remains dirty and reports
only verifiable retained artifact locations, or states that their locations are
unavailable, rather than silently treating the Save as successful.
Win32 is not compare-and-swap and the filesystem is not universal version
history; the implementation detects and contains the races it can establish,
rather than claiming an impossible guarantee for every concurrent actor.
For origin-bound `SKILL.md` on Linux/macOS, replacement requires a supported
atomic name exchange; the staged editor bytes and displaced entry survive
until verification. Unsupported filesystems fail the Save rather than falling
back to an unchecked overwrite. As with any POSIX rename, a separate process
holding an old file descriptor can write to that inode *after* its last
directory entry is removed; those later writes are not recoverable by pathname.
This application does not claim universal version history for non-cooperating
writers.

Saving through a supported symbolic link preserves the link itself and updates
its resolved target. The watcher maps changes observed on that resolved target
back to documents opened through the link. The workspace root remains the
primary recursive watch, but Open File and Save As register an additional
parent when a document lives outside that root. Explorer and Harness refreshes
remain scoped to the primary root; document conflict detection receives events
from every registered document parent.

The watch is event-driven (`notify` plus a 300 ms debouncer), never a polling
loop over the filesystem. The workspace root is watched recursively from the
moment it opens, even with no tab; each open document outside the root has its
parent directory watched non-recursively, and a symbolic link whose target
lives outside the workspace has the target's parent watched too, in addition to
the link's own location. The queued batches are drained on the app's 1 s
ticker, beside the recovery checkpoints — the drain adds no timer of its own
(a repeating timer of its own perturbs nsh's deferred editor focus), and
nothing is stat'ed until an event names a path; with the debouncer's 300 ms a
change reaches the app within about a second. A clean document is
re-read and adopted with a quiet **Updated from disk** notice and a short slip
of the text (about 6 px, `motion::ENTER_MS`; opacity only under reduced
motion). The reload is dropped unless the tab's disk-event generation and edit
revision are unchanged since the read began: an edit made during the read keeps
the buffer and its recovery record and raises the conflict banner, and a delete
or move noticed during the read is never cleared by the older answer. A dirty
document raises the conflict banner immediately, not at save. A file that was
moved or deleted shows **Moved or deleted on disk** with Save As. The app's own
save is never an external change: the freshly read stamp is compared with the
tab's last-write stamp and writes nothing when they match. If the watcher
cannot start, the app records a diagnostic and never blocks; saves keep their
own stamp check.

Reading for an open or a reload does not hold a file against other writers.
Windows opens the snapshot, and the `SKILL.md` entrypoint, sharing read, write
and delete, so another editor's atomic save (write a temp file, rename it over
the path) proceeds while the app reads. Consistency is proved after the read
instead: the path is opened again and must name the same object with the same
length and modification time, or the read is retried. The Agent Skill path
keeps its own entrypoint identity and directory-entry re-checks and falls back
to an unbound, still editable document when a replacement defeats them. No
file handle outlives a single read or write call.

Three properties of the bytes survive a round trip: **line endings**, **BOM**,
and **encoding**. The third was the expensive one to get wrong. Reading every
file through `String::from_utf8_lossy` meant a GBK or Shift-JIS document became
a wall of U+FFFD in the editor — and since a save writes the buffer back, one
Ctrl+S replaced the file with those replacement characters irrecoverably. A BOM
now decides the encoding outright, valid UTF-8 is taken at face value, and only
bytes that are neither reach the detector. The encoding travels with the loaded
file so the save re-encodes in it.

`encoding_rs` has no UTF-16 *encoder* — `Encoding::encode` silently emits UTF-8
for those two, which would write a UTF-8 body under a UTF-16 BOM and produce a
file nothing can read. They encode their own code units instead.

### Destructive lifecycle and recovery

Closing a dirty tab, closing the window, and replacing the workspace all pass
through one lifecycle decision. The decision walks every affected dirty buffer
and requires **Save**, **Discard**, or **Cancel** before the destructive action
can proceed. A Save must succeed before its buffer is released. The lifecycle
model also represents memory-origin documents. Saving one during a destructive
decision suspends that exact request while Save As runs; only a successful write
resumes the close or workspace replacement. Picker cancellation, Replace
cancellation, write failure, or a changed editor snapshot keeps the document
open on the same recovery path.

The destructive coordinator revalidates the affected documents immediately
before destruction. If another document becomes dirty, or a prompted document's
revision changes while a prompt is open, it is returned to the decision queue
and prompted for its current revision before the destructive action proceeds.

Asynchronous text changes have a different boundary. A `BufferSnapshot`
captures the editor revision and exact text used by destructive lifecycle
decisions. Review's `SourceSnapshot` records the revision and source generation
a request was prepared from, and in-flight work is bound to the originating
tab. Save As closes that tab and opens the saved copy under a new tab id, so a
result computed for the old source never presents itself against the new
document, even when its revision and text match. An edit or Save As while work
is in flight therefore leaves the current document untouched and asks the user
to run the operation again.

Recovery is optional application state, not a workspace format and not an
autosave of the source file. On Windows, encrypted checkpoint records live by
default in `%LOCALAPPDATA%\markturbo\recovery`; `MARKTURBO_DATA_DIR` redirects
the application-data root, making the candidate recovery location
`%MARKTURBO_DATA_DIR%\recovery`. The override must be absolute. Recovery storage
accepts only local fixed, removable, or RAM volumes: UNC paths, mapped/remote
drives, and every unsupported drive type are rejected before storage creation.
It revalidates the nearest existing ancestor before creation and the canonical
volume after creation. WebView and log paths may still use the absolute data
override; an unavailable recovery store is reported while editing and
source-file Save continue. DPAPI protects each record for the current user, and
a sibling temporary file plus sync and rename makes each completed checkpoint
atomic. Non-Windows builds deliberately have no plaintext fallback.

Workspace construction opens the requested folder and file before it starts
recovery. A deferred task opens the store, decrypts and verifies records, and
parses recovered Markdown on the background executor; the result returns
through the same fallible window-update path used by other async UI work. A
document edited while that work runs still creates checkpoint timing state
immediately. If its two-second dispatch deadline arrives before the store is
ready, the workspace keeps a persistent protection warning. When the store
arrives, it attaches the generation token without moving the original edit or
ten-second durable deadline. A matching tab accepts recovery only if it is still
clean and has not advanced
from the identity captured when startup began. A clean file opened while the
scan is running may also accept its matching record, while any edit or reload
keeps the current tab untouched and offers the older record separately under
its own key. The edited tab checkpoints under a distinct key; neither a late
scan nor its first checkpoint replaces the other editor's text. Existing
watcher conflict state is preserved.
Watcher events still mark affected documents during this interval, but startup
recovery is also an auto-reload barrier: automatic reload remains off until the
scan has completed, even when the setting is enabled.
Successful Save and confirmed Discard decisions made before the store is ready
queue only the recovery keys owned by those editor incarnations. An unseen
older checkpoint at the same path is not proof that a clean Save As owns that
record; it remains visible for independent recovery. The startup result
filters queued keys before restoring records. Once it has attached an
available store, it durably retires independent queued Saves while the exact
keys in a waiting destructive action keep their batch marker and close
continuation. If the store remains unavailable, the document stays open and
the failure is reported; editing and source-file Save remain available.
Restored dirty records are already durable, so they do not immediately rewrite
their checkpoint; they are scheduled for a ten-second refresh from that baseline.

The Windows production store validates the local-volume policy before it
creates the root, then takes lifetime ownership before it opens any record. It
holds a directory handle opened on the canonical root itself, rejects a final
reparse point, verifies the root's stable file-object ID after canonicalization
and before each operation, and retains an exclusive `.markturbo-recovery.lock`
handle. The lock deliberately rejects another markturbo instance instead of
letting two processes coordinate the same recovery directory. That instance
starts with recovery unavailable, reports why, and continues with editing and
source files intact. This is a recovery-storage interlock, not a lock on a
workspace or source document.

After an edit, a single earliest-deadline scheduler tracks the oldest edit not
covered by a durable checkpoint. It dispatches after two seconds without an
edit, but continuous edits cannot postpone that oldest uncovered edit beyond
the same two-second dispatch budget. Each attempt retains the exact snapshot
time and an absolute durable deadline: at most eight seconds after dispatch and
never later than ten seconds after the oldest edit it covers. Periodic refresh
is anchored to the durable baseline rather than completion, so a slow worker
cannot add a second ten-second delay. The background batch records
`store_returned_at` as soon as the store returns; deadline success or failure is
judged against that timestamp, rather than a later UI callback.

All documents due on one wake-up enter one ordered physical batch, while each
attempt owns its cancellation flag. A later edit, Save, Discard, or
source-identity change cancels only that stale snapshot without taking the
recovery mutation lock; other due documents continue to a durable checkpoint
instead of being starved by activity elsewhere. Protection and retention work
observe cancellation between bounded waves and before publication. A retention
scan stops early only when every current attempt is cancelled. A transaction
journal is the durable linearization boundary: cancellation before it prevents
publication, while a transaction that has crossed it finishes under the normal
transaction rules. There is only one physical checkpoint worker per workspace.
If it remains occupied past a logical attempt's deadline, the editor reports
the protection warning and retains the latest due schedule rather than spawning
an independent retry. Once that batch returns, the worker slot is released and
the scheduler immediately coalesces repeated edits into one follow-up batch for
the latest snapshot. A late or stale completion cannot clear a warning for a
newer revision; only a current successful checkpoint can do so.

The store verifies the recovery root, takes the mutation lock, and performs one
retention scan for each successful batch. DPAPI decode and checkpoint protection
use bounded parallel waves of at most four workers per stage; when those stages
overlap, their combined active work is capped at eight calls. Each wave is also
limited by the store byte bound. Quota decisions and durable writes remain
serial and preserve dispatch order.

Each request carries a generation token, so a checkpoint already in flight
cannot recreate a record after Save or Discard retires it. Capability state
(generations, active keys, and pending retirements) uses a short lock independent
from the recovery-root I/O lock. After a successful Save or confirmed Discard,
the destructive action writes and syncs a durable retirement marker before it
destroys the document or window. That marker is the non-restorable linearization
point: recovery hides every marked canonical record across interruption, while
background cleanup serializes with checkpoint I/O and retries after failure. A
post-persist marker-sync failure is retried by opening, decoding, and syncing
the exact existing marker; a different marker is rejected rather than replaced.
A multi-document destructive action writes one versioned batch marker, so all
confirmed Discard decisions become durable together or none do. Startup
reconciliation removes marked canonical records before deleting the marker;
cleanup failure leaves the marker in place and reports the condition instead of
exposing retired text. An unreadable, unsupported, or path/key-misbound marker
fails recovery closed rather than exposing a possibly retired record; that
recovery failure does not make editing or source-file Save unavailable.

While marker cleanup is pending, the workspace pauses checkpoint scheduling for
the retired document incarnation and content identity, including an otherwise
due dirty-buffer timer. An edit, a changed clarification answer, or a new tab at
the same path remains eligible for recovery. Retiring quarantined restored
answers does not suppress the current editor or its live answers. Before a
delayed destructive action proceeds, the workspace rechecks both editor
snapshots and newly authored answers; an answer entered during cleanup keeps
the document open and re-arms recovery.

Workspace keeps the keys collected for a pending destructive action until its
decision resolves. Separately, `RecoveryFlow` keeps queued retirement intent
distinct from durable cleanup ownership. `pending_recovery_retirements` records
the originating document when known, so a tab-close action waits only for its
own pending key. An unknown origin remains fail-closed for every destructive
action. A pending entry means a newer Save or Discard still needs its own
durable marker; it is not an owner.
`recovery_retirements` and
`recovery_retirement_batches` hold the exact single-key or batch ticket that
owns cleanup already made durable. An owner and queued intent for the same key
therefore mean that a later decision is waiting behind the current owner. When
that exact owner finishes, `RecoveryFlow` replays the queued intent to publish a
fresh marker. An edit cancels only the queued intent, while the durable owner
continues cleanup. Completion callbacks compare the complete ticket identity,
so a stale callback cannot remove or replace a newer owner.

A destructive action remains open while any relevant queued intent lacks a
durable marker. If an existing owner or retry must finish first, the action
resumes through the retirement continuation and rechecks the full key set; it
proceeds only after every relevant queued intent has acquired a durable owner.

The store registers active recovery keys under the capability lock. When it
chooses an eviction candidate it combines those live keys with the checkpoint
dispatch snapshot. A document that becomes dirty after work was queued is
therefore not treated as inactive merely because the worker has an older view of
the tab set. Before an eviction transaction performs recovery-root I/O, it
reserves every victim under that capability lock and then releases the lock. A
document activated while its record is reserved immediately receives a visible
protection warning and waits for a later checkpoint; it is never evicted as
inactive. An active or already-reserved candidate defers the transaction.

Retention is capped at 50 records, 32 MiB per record, and 128 MiB total;
records expire after seven days. Startup and completed checkpoint batches prune
expired records. Retention scans keep only the key, timestamp, path, and byte
size after validating a record; full recovered text and save metadata remain in
memory only for an actual recovery scan. A current same-key replacement first
accounts for the old file's metadata, count, and bytes, then treats it as
non-evictable without decrypting stale ciphertext that the new atomic write will
replace. Any real preparation or persistence failure falls back to a full scan,
so malformed and expired data is still reported and pruned; normal cancellation
does not pay that fallback cost before the latest text can catch up. A same-key
replacement that needs no eviction uses one atomic prepared-file replacement.
A write that evicts another record keeps the recovery transaction. Active
records are never eviction candidates, and a quota failure is visible to the
user. Retention scans do not read source documents; the recovery scan still
reads the source as needed to compute restore conflicts.

Replacing a checkpoint or evicting records is a small recovery-store
transaction. The store writes a validated journal, stages the affected old
records, publishes the new record, then writes a commit marker before cleanup.
On startup and before maintenance, it reconciles any journal: a published
transaction is finished (including the case inferred from its on-disk state),
while an uncommitted one is rolled back. If a fault leaves ambiguous or
conflicting artifacts, recovery reports the condition rather than presenting
them as ordinary records. The journal protects recovery retention only; it does
not promise a multi-file transaction for user documents.

After a successful Save or confirmed Discard, the matching editor
incarnation's recovery record is durably retired before long physical cleanup.
Recovery stores the source path, encoding, BOM, line endings, conflict stamp,
source identity, and decode-error state with the text. On restore, a changed,
unreadable, or missing source remains a conflicted dirty buffer and cannot
overwrite implicitly. Malformed, oversized, expired, unreadable, unavailable,
or failed recovery data is reported without blocking the editor or modifying a
workspace file. At startup, valid file-backed records from the process-global
per-user store are restored into the startup window without filtering their
source paths against `self.root`. Tab deduplication compares the stored paths
lexically, so equivalent canonical, relative, or link spellings can still be
distinct. A record from another workspace can therefore appear in that startup
window; matching-workspace recovery scoping does not exist yet. Two file-backed
records naming the same source remain distinct by their recovery keys rather
than collapsing into one tab or overwriting the ordinary file tab. In-memory
record restoration creates an independent pathless Markdown tab and preserves
the record's process-independent recovery key until Save As retires it.

### Settings: a file a person opens

Settings are TOML, at whatever `dirs::config_dir()` returns, plus `markturbo`.
Both halves of that were once hand-rolled and both were changed for the same
reason — the file is a user-facing artifact, not an internal cache.

TOML over JSON because a settings file is something people edit: it takes
comments, and it does not fail on a trailing comma. The format imposes one
constraint on the code, which is worth knowing before adding a field: every
scalar must be written before any table. `mt_core::settings::SettingsData`
therefore keeps ordinary scalar preferences first and the sole
`[[recent-targets]]` array table last. Its round-trip test covers that ordering;
`mt_app::settings::AppSettings` is the GPUI Global adapter, not a second schema.

The directory comes from `dirs` rather than four `cfg` branches. Windows and
Linux land where they did; macOS moved from `~/.config/markturbo` to
`~/Library/Application Support/markturbo`, which is the correction — macOS is
not an XDG platform, and a file in `~/.config` there is invisible to every macOS
convention for finding, backing up, or migrating application data.

There is no migration. An existing `settings.json` is not read and not deleted;
the user starts from defaults. That is the standing rule for this stage rather
than an oversight.

`AppSettings::update` is the only writer, and `global_mut` already pushes a
`NotifyGlobalObservers` effect — so the notification was always being sent and
nobody was listening. A single `observe_global` subscription is the backstop for
the writers that are not the settings page.

### Model credentials and outbound requests

Model configuration is reusable application state, not Translation state. The
settings file may contain the provider wire format, model name, base URL, and the
non-secret identity of a custom endpoint authorized to receive a vendor
environment credential. It never contains a newly entered credential. A legacy
`translate-api-key` value remains recoverable but inactive until the user approves
migration; migration writes and reads back the secure copy before removing the
plaintext field from disk. Settings writes are serialized across application
processes and reconcile that legacy field against the latest disk snapshot, so a
process opened before migration cannot restore the removed plaintext later. A
security-sensitive authorization is published to UI state only after its updated
settings snapshot reaches disk.

Model selection follows reusable precedence: the model saved in Settings,
`MARKTURBO_MODEL`, the legacy `MARKTURBO_TRANSLATE_MODEL`, then the selected wire
format's default. These values are non-secret and do not affect credential or
consent identity.

On Windows, persistent model credentials live in Windows Credential Manager. A
credential target includes the application, provider wire format, scheme,
normalized host, effective port, and normalized API base path. Session credentials
remain only in memory. Environment credentials apply automatically only to their
vendor-default endpoint; a custom endpoint needs an explicit authorization bound to
its exact credential target, so changing host, port, scheme, path, or wire format
invalidates that authorization.

Windows Credential Manager compares target names case-insensitively, while an API
path may be case-sensitive. The target therefore carries a lowercase SHA-256 digest
of the complete exact identity, including path case, instead of relying on its
human-readable components to remain distinct. A non-secret pending marker in the
same secure store keeps an indeterminate write quarantined across restarts until
rollback is verified or the user explicitly deletes or successfully replaces that
target. A global named Windows mutex serializes these transactions across
application processes and logon sessions, and readers check the marker both before
and after reading a credential.

Every endpoint is parsed before a request exists. Userinfo, query, and fragment
components are rejected. Remote endpoints require HTTPS with normal certificate
validation. Plain HTTP is limited to literal loopback IP addresses, is identified as
unencrypted in the disclosure, and bypasses proxies. Hostnames, including
`localhost`, are remote identities that require HTTPS and remain eligible for the
configured system proxy. Redirects are disabled, so authentication and request
content cannot follow a response to a different identity.

The UI prepares the immutable outbound content first, shows the operation, endpoint
identity, local/remote and transport facts, and content scope, then consumes a
one-use authorization before transport or subprocess execution can run. Opening,
editing, rendering, searching, instruction/Skill discovery, local translation
cache reads, context resolution, and recovery create no such authorization and
send no model request and spawn no coding agent CLI process.

The same one-use authorization discipline governs the local read-only coding
agent CLI adapter boundary (`mt-core`, approved 2026-12-15 for Goal 28): only
built-in verified read-only profiles (starting with `pi` in non-interactive
stdin → stdout JSON-envelope framed `--mode json` print mode with hard-coded
tool-disabling flags and strict `pi v1.10.0` `message_end`
`message.stopReason == "stop"` + terminal `agent_settled` validation) are
admissible. Verification is strictly execution-free before consent: the adapter
authenticates trusted binary identity against a built-in conformance-verified
release manifest binding each exact image SHA-256 digest (and optional OS
publisher/Authenticode signature paired with that digest) to an approved `pi`
profile version (refusing `.cmd`/`.bat`/`.ps1` shims, shell interpreters,
workspace-planted binaries, arbitrary user hashes, and tampered/unverified
binaries), binds one-use consent to the exact verified image identity, full
argv, and frozen request, and enforces platform-bound verification through OS
image load (Windows: `FILE_SHARE_READ`-only handle hash +
`GetFinalPathNameByHandleW` + reparse-point check + suspended `CreateProcessW`
Job attach + OS-provable image-object identity—either via
`DEBUG_ONLY_THIS_PROCESS` inspecting `CREATE_PROCESS_DEBUG_EVENT.hFile` with
`GetFileInformationByHandleEx(FileIdInfo)` comparing full `FILE_ID_INFO`
(`VolumeSerialNumber` + 128-bit `FileId`, failing closed if `FileIdInfo` is
unavailable) before `DebugActiveProcessStop`, or complete frozen ancestor
directory handles opened with sharing-checked `FILE_LIST_DIRECTORY` access
(volume root to leaf parent without `FILE_SHARE_DELETE` and zero reparse
points) / an OS-protected non-user-writable install dir, never path-string
comparison alone, terminating via `TerminateProcess` whenever proof fails;
the same `FILE_ID_INFO` identity and held namespace are rechecked immediately
before the suspended launch;
Unix:
the canonical spelling is derived from the opened descriptor (never a second
path walk), the descriptor must be a regular executable opened with
`O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`, and the sealed immutable image such as
Linux `memfd_create` with `F_SEAL_*` is executed through its kept-CLOEXEC
descriptor (no clear/restore `fcntl` window); or
fail-closed refusal where immutability cannot be guaranteed). Each run isolates
`current_dir` and agent config
(`PI_CODING_AGENT_DIR` / `--agent-dir`) to an empty per-invocation temp root
under a default-deny environment allowlist with no shell-command credential
hooks, passes JSON-framed request bytes strictly over stdin, enforces
wall-clock timeout and stdout/stderr byte caps with pre-execution stable-Rust
Windows non-breakaway Job Object attachment (`CREATE_NO_WINDOW` +
`CREATE_SUSPENDED` / `ChildExt::main_thread_handle` or direct Win32
`CreateProcessW` + `PROC_THREAD_ATTRIBUTE_JOB_LIST`) or Unix process-group
kill, and re-verifies `SourceSnapshot` and disk stamp both before offering the
inline diff and again when Accept is pressed. Arbitrary user executables, full-file selection replacement,
and silent per-session trust bypasses are refused.

Transport and adapter failures are converted to content-free diagnostics;
credentials, request bodies, CLI payloads, and provider/CLI response bodies are
not formatted into application errors or logs. The executable installs a no-op
tracing subscriber before `env_logger`: this disables tracing's optional log
bridge, which Linux UI dependencies enable and which would otherwise forward
genai's raw response-body trace events under `RUST_LOG=trace`. Agent Skill
packages cross a production adapter seam only as the frozen entries that
produced the displayed path, byte-size, and inclusion-reason inventory.

Agent Skill Review binds its package to the directory identity captured when
`SKILL.md` was loaded, not to a pathname that an agent can retarget before
consent. `mt_core::agent_artifacts::package` reads supporting files under that
authenticated root, revalidates the same identity before use, and passes
verified loaded bytes to the editor when navigating a finding. An unsaved
`SKILL.md` uses the frozen editor snapshot for its entrypoint; recovery records
without an original directory binding remain editable but cannot silently
gain Agent Skill Review authority from their stored path. Save As establishes
a new binding only after a verified write.

A no-argument launch deliberately shows the Welcome state; `markturbo .` is the
explicit terminal form for opening the current directory, and any other path
argument still bypasses Welcome. **Don't show this again** persists one scalar
preference and immediately opens a pathless Markdown buffer; later no-argument
launches do the same. Welcome stores at most ten MRU file or workspace paths,
their kind, and a display name. It stores no document content. Missing or
mismatched entries remain visible and removable, while valid entries re-enter
the same file/workspace open paths used by pickers and drag-and-drop.
The ten-target bound is covered in settings state by
`settings::tests::recent_targets_are_mru_deduplicated_and_capped` and across a
restart by the `RECENTS` phase of `.harness/mt.py accept goal-03`, which seeds
eleven isolated persisted targets, requires ten persisted after a restart and
the Welcome's five rows, and proves a missing entry remains visibly marked and
inert.

### Background parsing

`markdown-rs` is superlinear in the *number of blocks*: on this repo's fixtures,
10x the input costs ~65x the time (~13s for 100K lines). This is upstream — the
same curve appears with the parser's own default constructs, and a single huge
paragraph with the same byte count scales linearly.

We cannot fix that, but we can make it not matter: `DocumentView` reparses on a
background executor after a 180ms debounce, and discards results that a newer
edit has superseded. The editor and the previous parse stay live meanwhile.
`a_huge_document_is_slow_enough_to_require_background_parsing` documents the
measurement that justifies the machinery — and will fail if it stops being true.

### Translation preserves structure, not by asking nicely

A prompt saying "don't translate code" is not a guarantee. Instead the document
engine splits a scope into translatable and verbatim segments that **tile the
range exactly** — concatenating them reproduces the source byte-for-byte — and
sends only prose. Fenced code, inline code, math, diagram source, MDX, link
targets, autolinks, frontmatter, block markup (`#`, `-`, `>`, `1.`), and table
pipes are all verbatim.

`markup_survives_a_provider_that_rewrites_everything` asserts the strong form:
even a provider returning unrelated text cannot damage document structure.

Translation output is non-destructive: `translate/bilingual.rs` pairs every
top-level block with its exact source bytes, and the app opens an aligned
reading view instead of writing the editor buffer. The same block model feeds
the content-addressed cache (`translate/cache.rs`): a SHA-256 over the wire
format, normalized endpoint, model, target language and exact source block
bytes. A fully cached view resolves no credential and opens no socket. The
SQLite file lives in the per-user data directory, uses WAL with
`wal_autocheckpoint = 0` and `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE`, and is bounded
including its checkpoint peak; refused roots (Git worktrees, redirected links,
hard links) degrade to cache misses.

## What was deliberately not built

Per the historical v0.1 non-goals: no knowledge graph, backlinks, canvas, PKM system, proprietary
format, WYSIWYG, collaboration, sync, accounts, plugin marketplace, extension
runtime, terminal, debugger, LSP IDE, git client, vector DB, RAG, or AI chat
sidebar. Agents live in Codex, Claude Code, Cursor, and the terminal; this app
owns the workspace they consume.

Also not built, and why:

- **A dock/panel system.** The workspace owns one two-row, three-track frame:
  title and body resolve the same retained, user-owned panel widths, while the current
  window width only clamps that render. Boundary handles update those owned
  widths directly. A nested `h_resizable` would introduce a second, previous-
  frame geometry source and can let title and body diverge after a window-state
  transition. `DockArea` remains available if freeform panels are ever wanted.
- **A generic plugin platform.** The renderer registry is the extension point
  that was actually needed.

### Reversed: the HTTP client

This section used to say translation shells out to `curl`, and that adding a
TLS stack for one optional endpoint was not worth the build cost. That was a
defensible answer to the question as it stood — one endpoint, one wire format.
The question changed to *many providers, robustly*, and the reasoning did not
survive it.

What the original decision underweighted was not aesthetics. It was this:
`post_json` had **zero test coverage**, in a file with 307 lines of tests.
Everything around it was tested — provider selection, key precedence, endpoint
construction, response shapes — and the one part that talked to the network was
not, because testing it needed a real `curl` binary and a real server. "What
does a 401 turn into for the user?" was unanswerable without going online. A
library client is pointed at a local `TcpListener`, so that question now has a
test.

Two lesser failures came with it. `--max-time 120` is a *total transfer*
timeout, so it cannot distinguish a dead host from a large document that is
legitimately still streaming — and it is uncancellable, so a user who clicked
Translate waited the full two minutes for a typo'd hostname. And the error text
was `curl`'s, not the application's.

The replacement is [`genai`], a multi-provider client covering Anthropic,
OpenAI (both Chat Completions and Responses), Gemini, Ollama, Bedrock, Vertex,
Groq, DeepSeek, xAI, OpenRouter and more — so provider knowledge that used to
live in this repository as hand-written request shapes and response extractors
now lives upstream, where it is maintained.

**The cost, stated plainly:** 41 crates that were not being compiled before,
including `tokio`, `hyper`, `reqwest`, `tower`, `mio`, and `ring`. That is a
real trade and it is bigger than the one this section originally declined to
make.

An earlier draft of this paragraph claimed the async stack was already paid for
— that `tokio`, `hyper` and `rustls` arrived via `gpui-component-assets` and so
cost nothing here. That was wrong, and it is worth recording why, because the
mistake is easy to repeat: `gpui-component-assets` declares `reqwest` only under
`[target.'cfg(target_family = "wasm")']`, so on every target this application
actually builds for, none of it was ever compiled. `cargo tree --target all`
folds the wasm branch in and reports a smaller delta; measuring the target you
ship is the only number that means anything. Measured on
`x86_64-pc-windows-msvc`, the mt-app dependency set goes from 510 to 551.

Two things bound it:

- **No C toolchain.** `genai`'s default feature reaches `reqwest/rustls`, which
  selects `aws-lc-rs` and therefore `aws-lc-sys` — a C library needing `cmake`
  and `nasm` on Windows. Selecting `reqwest/rustls-no-provider` with `rustls`'s
  `ring` provider instead removes every `aws-lc` crate from the graph. The
  trade is that nothing installs a crypto provider automatically, so
  `rustls::crypto::ring::default_provider().install_default()` runs inside the
  same `OnceLock` that builds the client, immediately before `Client::builder()`
  — which is the only ordering that works, because reqwest panics during client
  construction rather than at request time when no provider is installed.
- **No second runtime in the UI.** `genai` is async, but provider transport is
  in the optional `mt-core/model-transport` feature. `TranslationService`
  remains **synchronous** at its document interface:
  one shared `tokio` runtime, built with `rt-multi-thread` and a single worker,
  is driven with `block_on` from the background task that already runs the
  translation. Multi-thread rather than current-thread is not a preference: a
  current-thread runtime is driven only by whichever thread calls `block_on`,
  and GPUI hands each background task an arbitrary pool thread. The app enables
  this core feature for shipping, while a default core-only build has no model
  transport dependency.

[`genai`]: https://crates.io/crates/genai

## Extension points

Ordered by how cheap they are:

1. **A diagram technology** — implement `BlockRenderer`, register it, add the
   fence language. Nothing else changes.
2. **A skill discovery convention** — one row in `harness::HARNESSES`, which is
   what `skill::discovery_roots` reads. A harness that shares an existing
   directory costs nothing further; dedup collapses the overlap.
3. **A translation wire format** — add a `Provider` variant and map it to a
   `genai::adapter::AdapterKind`. A vendor that speaks an existing format needs
   only a base URL, which is a settings change, not a code one.
4. **A document type** — a `DocType` variant plus its recognition rule.
5. **A split layout** — a `Layout` variant plus its entry in `available_for`.
   `Layout` names its own renderer (`Layout::preview`), so "which pane shows
   what" is answerable from the layout alone rather than from a second control.

## Known limits

- PlantUML needs a local install. Everything else is self-contained.
- The WebView preview runs on Windows, macOS, and Linux (WebKitGTK).
- MDX components render as placeholders; there is no MDX runtime.
- A web preview page whose escaped UTF-16 length exceeds the WebView2
  `NavigateToString` limit shows a diagnostic; the editor and native preview stay live.
- Only user-initiated, one-use-consented model operations (Semantic Review,
  Approved Revision, uncached Translation segments, and—under the 2026-12-15
  contract amendment—selection-scoped built-in read-only local coding agent CLI
  adapters) can transmit disclosed document content off-device or spawn a local
  coding agent CLI subprocess. Opening, editing, rendering (aside from the
  explicit local PlantUML diagram helper when installed), searching, discovery,
  local translation cache reads, context resolution, and recovery issue no
  outbound model requests and spawn no agent CLI. The Web preview's sandbox and
  resource policy are separate from model transport. See Web preview isolation
  above.

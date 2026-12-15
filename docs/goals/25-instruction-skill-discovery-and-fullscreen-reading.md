# Goal 25 — Instruction & Skill Discovery and Distraction-Free Full-Screen Reading

Status: ready

**Prerequisite:** none (starts on `main`; independent of Goal 24's deferred live-desktop checks).

**Core Design:** [Goals 25–28 Core Design](../design/goals-25-28-core-design.md).

## Purpose & Intended Advance

MarkTurbo is evolving into a fast viewer and reviewer for project-level and
user-level agent instruction files (`AGENTS.md`, `CLAUDE.md`, `.cursorrules`,
`.cursor/rules/*`, `*.instructions.md`, etc.) and Agent Skills (`SKILL.md` +
supporting `references/`, `scripts/`, `assets/`).

Today, `mt-core::agent_artifacts` already discovers workspace and global skills
and instructions, but `mt-app` only invokes workspace-only discovery inside the
Effective Agent Context panel (`state/context.rs`), `.cursorrules` at the
workspace root is not yet recognized as an instruction artifact, and reading
always keeps the title row and Shoji sidebar chrome visible.

After this goal ships, a developer can:

1. **Discover and switch across every project-level and user-level instruction
   file and Agent Skill from one fast surface** — seeing clear origin
   (`Project` vs `User`/`Global`), harness attribution, and for each Skill its
   `SKILL.md` entrypoint plus navigable supporting files (`references/`,
   `scripts/`, `assets/`), opening any entry in one click or via keyboard
   switcher without hunting through raw filesystem trees.
2. **Enter and exit distraction-free full-screen reading mode** — hiding window
   chrome (sidebar and title row) to dedicate the viewport to calm rendered
   reading of the active instruction or skill file, with clean keyboard toggle
   and `Escape` integration into the single Escape layer stack (`state/layer.rs`)
   without remounting the underlying document state.

## Material Scope & Constraints

### Discovery (`mt-core` + `mt-app`)

- **Complete instruction & skill recognition:**
  - Extend `mt-core` (`DocType` and `agent_artifacts::instruction`) so root
    `.cursorrules` (in addition to `.cursor/rules/*`, `AGENTS.md`, `CLAUDE.md`,
    `CLAUDE.local.md`, `GEMINI.md`, `QWEN.md`, `AGENT.md`, `*.instructions.md`)
    is recognized as a first-class instruction artifact and classified as an
    openable document (`DocType::is_agent_artifact() == true`,
    `DocType::is_document() == true`).
  - Support both **project-level** (workspace) and **user-level** (global
    harness directories via `agent_artifacts::harness::global_roots()` and
    `instruction::global_roots()`) discovery in one unified, deduplicated
    inventory model in `mt-core`, keeping tests hermetic (explicit root
    injection or opt-in global toggle so tests never read the host user's real
    home directory).
  - For each discovered Skill, expose both its `SKILL.md` entrypoint and its
    supporting files under `references/` (plus `scripts/` and `assets/` where
    present and text-openable) in the tree/switcher so reviewing a skill's
    reference docs takes one click.
  - Reuse `DiscoveryCache` (or equivalent stamp-validated caching) for global
    roots and keep workspace discovery off the UI thread with latest-wins
    `TicketSlot` cancellation so stale scans never overwrite newer workspace
    state.
  - Preserve canonical-path deduplication and alias recording; broken symlinks
    or unreadable directories produce diagnostics or empty results without
    panicking or blocking the UI.
- **Fast tree & keyboard switcher (`mt-app`):**
  - Surface project-level and user-level instruction files and skills in the
    sidebar tree and/or a dedicated fast switcher filter in the command palette
    (`Ctrl+P` / quick switcher) with instant substring/path filtering, clear
    `Project` / `User` origin grouping or labels, and keyboard navigation.
  - Opening any discovered instruction file, `SKILL.md`, or `references/*` file
    opens or focuses its tab via existing `AppState` file-open paths and
    participates in live disk watching (`state/disk.rs`).
  - Keep discovery 100% local-only: zero outbound network calls, zero consent
    prompts, zero glow (`Heat`).
  - Virtualize unbounded lists (following `nsh_core::element::list`) if the
    artifact list can grow large.

### Full-Screen Reading Mode (`mt-app`)

- **Distraction-free reading state:**
  - Add a full-screen reading mode toggle (keyboard shortcut — e.g. `F11` or
    `Mod+Shift+F`-free binding documented in `ui/room.rs` without conflicting
    with existing `ROOM_KEYS` — plus an accessible UI control in the titlebar
    or menu).
  - In full-screen reading mode:
    - The reading surface takes the full viewport width and height with a
      comfortable centered reading measure from `ui::tokens`; the Shoji
      sidebar (including the 44 px collapsed edge strip) and title row are
      hidden from layout.
    - Entering full-screen reading switches the visible view to rendered
      Preview (or keeps rendered Preview active) without losing the tab's
      mounted editor state, caret, selection, scroll position, or undo history
      upon exit.
    - Exiting full-screen reading (via the toggle shortcut, `Escape`, or a
      quiet hover/focus-reachable exit control) restores the prior pane (`Edit`,
      `Split`, or `Preview`) and prior sidebar open/collapsed state exactly.
    - Request the OS window fullscreen state through `nsh` when supported by
      the runtime, while ensuring layout chrome-hiding works identically in
      `nsh_testing::Headless`.
  - **Escape layer & modal precedence:**
    - Register full-screen reading in `state/layer.rs`'s single `LAYERS` stack
      below modals (`Guard`, `Consent`, `Palette`, `Settings`, `TitleMenu`), so
      `Escape` closes an open palette or consent card first and exits
      full-screen reading only when it is the top active layer.
    - Recovery, external-change conflict, and unsaved-changes guard banners
      remain visible and actionable in full-screen reading mode.
  - **Motion & tokens:**
    - Use only `ui::tokens` and `ui::motion` tokens; honour
      `motion::reduced_motion()`. Zero raw duration/easing literals.

### Architecture & Non-Goals

- **1 Goal = 1 PR.** Keep every modified or newly created source/test file
  `<= 999 LOC`. Keep `mt.py arch-metrics` passing (`oversized_files: []`,
  `state_to_ui_refs: []`).
- **Non-goals for Goal 25:** side-by-side translation (Goal 26), editor
  enhancements or save workflow changes (Goal 27), local agent CLI integration
  (Goal 28), or live-desktop frame-cost/visual matrix runs (deferred per
  Goal 24).
- **Reversible defaults:** Stop and report at once only if an irreversible or
  out-of-bounds decision arises (for example, `nsh` 0.9.0 lacking a required
  window fullscreen API that forces a contract change — note that viewport
  chrome-hiding is still fully implementable even if OS window fullscreen is a
  no-op in headless). Otherwise take and report clean, reversible defaults
  (such as exact shortcut choice, switcher filter UX, and centered reading
  measure token).

## Done when

Every item below is verified headlessly during the run without human
intervention, and the final report pairs each item with its command and result:

1. **Core discovery & classification tests pass (`mt-core`):**
   - Unit/integration tests prove `.cursorrules`, `.cursor/rules/*`,
     `AGENTS.md`, `CLAUDE.md`, `CLAUDE.local.md`, `*.instructions.md`, and
     `SKILL.md` + `references/*` are discovered across both injected project
     roots and injected user/global roots with deterministic ordering,
     canonical-path deduplication, alias preservation, and zero reads of the
     host machine's real home directory.
   - Unreadable directories, noise directories (`node_modules`, `.git`,
     `target`), and broken symlinks fail gracefully without panicking or
     leaking unrelated Markdown files.
2. **Headless discovery UI & switcher tests pass (`mt-app`):**
   - `nsh_testing::Headless` tests (selecting controls via stable `.test_id(..)`
     and accessible labels) prove:
     - Project-level and user-level instruction files and skills (including
       skill `references/` files) appear with distinct origin attribution.
     - Filtering in the switcher narrows results deterministically and
       selecting an entry opens the exact file in a tab (or focuses its
       existing tab).
     - Superseding an in-flight workspace discovery with a newer workspace open
       drops the stale scan result (ticket-guarded).
3. **Headless full-screen reading tests pass (`mt-app`):**
   - `nsh_testing::Headless` tests prove:
     - Toggling full-screen reading hides the sidebar and title row and
       presents the rendered reading surface.
     - Toggling off restores the exact prior view (`Edit` / `Split` /
       `Preview`) and prior sidebar state without remounting the active tab's
       source editor (verified by retaining editor caret/text/undo state across
       enter → exit).
     - `Escape` closes higher layers (e.g. command palette) before exiting
       full-screen reading, and exits full-screen reading when it is the top
       layer.
     - Reduced-motion fallback runs without spatial translation and without
       panics.
     - External-change conflict / recovery banners remain reachable while in
       full-screen reading mode.
4. **Architecture & workspace gates pass:**
   - `uv run --locked --project .harness .harness/mt.py check ci` exits `0`
     (`GATE: PASS`).
   - `uv run --locked --project .harness .harness/mt.py arch-metrics` exits `0`
     with empty `oversized_files` and `state_to_ui_refs`.
   - Every new or touched hand-written source and test file is `<= 999 LOC`.
   - Docs (`docs/architecture.md` slice map if a new slice is added, and
     `README.md` shortcuts/usage if user-visible controls changed) stay
     accurate.
5. **Deferred live-desktop verification recorded, not faked:**
   - Any OS-compositor full-screen window chrome or live-desktop visual/frame
     check is explicitly listed under pending live-desktop verification
     (referencing Goal 24) rather than claimed from headless runs.

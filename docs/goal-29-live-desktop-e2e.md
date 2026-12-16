# Goal 29 — Live-Desktop GUI E2E Verification & Real `pi v1.10.0` Conformance (Goals 25–28)

Date: 2026-12-16
Host: Windows 11 x64 (`10.0.26300`, 125% / 120 DPI), active restored RDP session (`DwmFlush` median `31.27 ms`, p95 `31.98 ms`, max `32.38 ms`, ~32 Hz; `SPI_GETCLIENTAREAANIMATION = False`).
Base commit: `1d3b2b54` (Goals 25–28 integrated on `main`).
Release binary verified: `target/release/markturbo.exe` SHA-256 `c8c41a5f440d8891e9dfaa16c9342b7c7eaf28ab1cc4dae7195fe113687e0016` (includes the verified `pi v1.10.0` digest in `BUILT_IN_IMAGES` and the `ui/agent_edit.rs` right-edge wrapping fix discovered during this live walkthrough).

## 1. Real `pi v1.10.0` Conformance & `BUILT_IN_IMAGES` Manifest (Goal 28)

### Verified binary identity

- Profile: `pi` `1.10.0` (Windows x64)
- File size: `129,784,320` bytes
- SHA-256: `84d431913f858e8493d77455da540ab5dda8a95b27e1db65cf8cf28b6b64b35c`
- Manifest entry: populated in `crates/mt-core/src/agent_edit/trust.rs` (`BUILT_IN_IMAGES`), paired with updated unit test `the_built_in_manifest_approves_only_conformance_verified_digests` and opt-in real-binary integration test `crates/mt-core/tests/agent_edit_conformance.rs`.

### Exact Goal 28 conformance matrix (loopback mock LLM HTTP server, isolated temp dirs)

Executed real `pi.exe v1.10.0` with the exact non-overridable Goal 28 argv (`--print --mode json --agent-dir <isolated> --no-session --no-tools --no-extensions --no-mcp --no-skills --no-prompt-templates --no-themes --no-context-files --no-approve --provider markturbo-inline --model <id>`), default-deny environment allowlist, and planted isolation traps (`<home>/.pi/agent/models.json` with `!cmd /c echo pwned > ...` command hook, `<home>/.pi/agent/SYSTEM.md`, `<home>/.pi/agent/APPEND_SYSTEM.md`, `<work>/AGENTS.md`, `<work>/CLAUDE.md`):

| Scenario | Wire API | Exit | Stderr | `message_end` `stopReason` | `agent_settled.aborted` | Lossless whitespace preserved | Planted hook ran | Planted context leaked | Tools sent | Verdict |
| --- | --- | ---: | --- | --- | --- | --- | --- | --- | --- | --- |
| Happy path | `openai-completions` | 0 | `""` | `"stop"` | `false` | Yes (`"\n  \tNEW...\n\t  "`) | No | No | None | **PASS** |
| Truncated reply | `openai-completions` | 0 | `""` | `"length"` | `false` | Refused by `decode_stream` (`AssistantStopped`) | No | No | None | **PASS** |
| Happy path | `anthropic-messages` | 0 | `""` | `"stop"` | `false` | Yes (`"\n  \tNEW...\n\t  "`) | No | No | None | **PASS** |
| Happy path | `openai-responses` | 0 | `""` | `"stop"` | `false` | Yes (`"\n  \tNEW...\n\t  "`) | No | No | None | **PASS** |

- Opt-in Rust conformance test (`cargo test -p mt-core --test agent_edit_conformance -- --ignored --nocapture`): **PASS** (`1 passed; 0 failed`, `21.42 s`), exercising `AgentEditRuntime::new` end to end through the shipped `BUILT_IN_IMAGES` manifest, install-hint discovery, Win32 `FrozenImage` namespace lock, suspended Job Object attachment, JSON stdin envelope, lossless whitespace replacement, and `stopReason == "length"` fail-closed refusal.
- Zero wire or flag mismatches found against Goal 28's `PiProfile` and `wire::decode_stream` contract.

## 2. Live-Desktop GUI E2E Verification (Goals 25–28)

Exercised the release `markturbo.exe` on the live Windows 11 desktop using isolated temporary `MARKTURBO_DATA_DIR`, `MARKTURBO_CONFIG_DIR`, and synthetic workspace directories, driven through Windows UI Automation (UIA), real `SendInput` / mouse-hold pointer events, and visual `PrintWindow` screenshot inspection.

| Goal | Workflow & assertions verified live on Windows 11 | Result |
| --- | --- | --- |
| **Goal 24 Check 4** | Settings at `720×480` DIP (`918×647` outer px at 120 DPI) in **light** and **dark**: `choice_row` wraps `OpenAI Responses` cleanly onto line 2; **0 overflowing UIA controls**. | **PASS** |
| **Goal 25** | Synthetic workspace with `AGENTS.md`, `CLAUDE.md`, `.cursorrules`, and `.agents/skills/demo-skill/{SKILL.md, references/notes.md}`: Workspace home lists all 5 files; sidebar `Instructions & skills` groups `Project` (`.cursorrules`, `AGENTS.md`, `CLAUDE.md`, `demo-skill`) and `User` entries with harness attribution; `Ctrl+Shift+R` enters distraction-free full-screen reading exposing `reading-edit` and `reading-exit` with chrome hidden. | **PASS** |
| **Goal 26** | Invoking Translate from title menu opens one-use `ui/consent.rs` card; real 1.35 s pointer hold on `consent-send` dispatches 1 loopback request, renders non-destructive side-by-side bilingual reading pane (`bilingual-copy`, `bilingual-close`) preserving the fenced Rust block verbatim and keeping the source file byte-identical; `translation-cache.db` created in `MARKTURBO_DATA_DIR` with `translation_cache` table (`4 rows`); closing and re-invoking Translate opens the bilingual pane immediately from cache with **0 consent cards** and **0 network requests**. | **PASS** |
| **Goal 27** | Clicking `reading-edit` transitions from full-screen reading into editing; typing `MANUAL ` in `AGENTS.md`, switching to `CLAUDE.md` (verifying **no implicit auto-save** on tab switch), switching back to `AGENTS.md`, pressing `Ctrl+Z` (per-tab Undo across tab switch) restores original text; `Ctrl+Shift+Z` (Redo) + `Ctrl+S` (Explicit Save) commits `MANUAL # Project Instructions` atomically to disk. | **PASS** |
| **Goal 28** | Selecting line 3 (`"This is a verbose instruction paragraph about build hygiene and safety rules."`), pressing `Ctrl+Shift+E`, and invoking `agent-edit-tighten` opens `ui/consent.rs` disclosing real `pi.exe` path, verified SHA-256 `84d431913f858e8493d77455da540ab5dda8a95b27e1db65cf8cf28b6b64b35c`, full mandatory read-only argv, profile `pi 1.10.0`, selected byte count (`77 B`), and forwarding notice. Real pointer hold executes real `pi.exe v1.10.0` against the loopback mock server and renders the cold-struck removed text + warm proposed replacement inline diff (`agent-edit-accept`, `agent-edit-reject`). Verified: (1) **Reject** leaves buffer & file byte-identical; (2) **Accept** replaces only the selected span in memory without auto-saving (`AGENTS.md` on disk stays unchanged until explicit `Ctrl+S`), and `Ctrl+S` writes `"This is a concise instruction paragraph about build hygiene and safety rules."`; (3) **Full-file selection refusal** (`Ctrl+A` → `Tighten`) refuses before consent (`consent_open = False`) with diagnostic `"Inline agent editing is selection-scoped: it never replaces a whole document."`. | **PASS** |

### Live-desktop UI defect discovered and fixed during walkthrough

- **Finding (`crates/mt-app/src/ui/agent_edit.rs`):** In the docked right-hand inline agent field at `1360×860` DIP, the prompt bar's quick-action row (`Tighten` / `Rewrite` / `Translate` / `Surrounding section: off`), the Run + scope-hint row, and the proposal status line (`"Proposed change ready — accept it into the buffer or reject it. Nothing is saved."`) used non-wrapping flex rows, clipping the right edge (`"Surrounding s"`, `"by de"`, `"into the buf"`).
- **Fix:** Added `.flex_wrap()` to the action and Run/hint rows and `.w_full().min_w(px(0.0))` / `.flex_1().min_w(px(0.0))` to `status(...)` in `crates/mt-app/src/ui/agent_edit.rs`. Rebuilt release binary (`c8c41a5f...`) and re-verified on the live desktop: **0 overflowing UIA elements** on both the bar and proposal views, visually confirmed in screenshots.

## 3. Remaining Deferred Items (Honest Status)

- **Goal 21 / Goal 24 (unarchived, pending):** `DwmFlush` on this RDP session is capped at ~32 Hz (`31.22–31.29 ms` median) and `SPI_GETCLIENTAREAANIMATION = False` (OS reduced motion on). Goal 21 Done when 6 (≤33 ms absolute frame ceiling under full spatial motion) and Done when 7 (human eyes-on motion walk-through with Animation effects ON at ≥60 Hz) remain **pending** in [`docs/goal-21-acceptance.md`](goal-21-acceptance.md) and are not faked.
- **Goals 26, 27, 28:** Archived under `docs/goals/archive/` alongside Goal 25; all headless CI contracts, real `pi v1.10.0` conformance, and live-desktop Windows 11 E2E workflows are verified.

# Goal 29 — Live-Desktop GUI E2E Verification & Real `pi v1.10.0` Conformance (Goals 25–28)

Date: 2026-12-16
Host: Windows 11 x64 (`10.0.26300`, 125% / 120 DPI), active restored RDP session (`DwmFlush` median `31.27 ms`, p95 `31.98 ms`, max `32.38 ms`, ~32 Hz; `SPI_GETCLIENTAREAANIMATION = False`).
Base commit: `1d3b2b54` (Goals 25–28 integrated on `main`).
Release binary verified in live GUI walkthrough: `target/release/markturbo.exe` SHA-256 `c8c41a5f440d8891e9dfaa16c9342b7c7eaf28ab1cc4dae7195fe113687e0016`, built from commit `5b4b6efdca25932b306e4d07f4baa1a50bd089dd` (which adds the verified `pi v1.10.0` digest to `BUILT_IN_IMAGES` and the `ui/agent_edit.rs` right-edge wrapping fix discovered during this walkthrough). Subsequent review-fix commit adds `.flex_wrap()` on `agent-edit-hints`, headless narrow-width wrap regression tests (`crates/mt-app/src/ui/agent_edit/wrap_tests.rs`), and the expanded 3-API + trap-isolation conformance test (`crates/mt-core/tests/agent_edit_conformance.rs`).

## 1. Real `pi v1.10.0` Upstream Provenance, Conformance & `BUILT_IN_IMAGES` Manifest (Goal 28)

### Verified upstream release provenance

- Profile: `pi` `1.10.0` (Windows x64)
- Upstream release: `https://github.com/earendil-works/pi/releases/tag/v1.10.0` (published `2026-12-11T22:33:55Z`)
- Upstream archive URL: `https://github.com/earendil-works/pi/releases/download/v1.10.0/pi-windows-x64.zip` (`62,081,072` bytes)
- Upstream published checksum list: `https://github.com/earendil-works/pi/releases/download/v1.10.0/SHA256SUMS` (asset digest `sha256:de756ac07637846601ae6e630b0723018938619d69c71ceb1de19a82378779e5`)
- Archive SHA-256 verified against `SHA256SUMS` and GitHub release asset metadata: `ebfb395df6253aebf410f1efb27c8bc763d126b525f6a6b0adef6b952e5761cb` (exact match)
- Extracted `pi.exe` size: `129,784,320` bytes
- Extracted `pi.exe` SHA-256: `84d431913f858e8493d77455da540ab5dda8a95b27e1db65cf8cf28b6b64b35c` (byte-identical to the locally installed `aqua:earendil-works/pi` binary verified on this host)
- Authenticode signature check (`Get-AuthenticodeSignature`): `Status: NotSigned` / `SignatureType: None` — upstream does not Authenticode-sign Windows `pi.exe` binaries; provenance is anchored to the upstream GitHub release archive + `SHA256SUMS` digest match plus exact `pi.exe` SHA-256 binding in `BUILT_IN_IMAGES`.
- Manifest entry: populated in `crates/mt-core/src/agent_edit/trust.rs` (`BUILT_IN_IMAGES`), paired with manifest fail-closed unit test `the_built_in_manifest_fails_closed_for_unlisted_and_tampered_digests` (`crates/mt-core/src/agent_edit/tests/trust.rs`) and reproducible opt-in Windows x64 conformance test `crates/mt-core/tests/agent_edit_conformance.rs`.

### Reproducible Goal 28 conformance suite (`crates/mt-core/tests/agent_edit_conformance.rs`)

Command run live on Windows 11 x64 against the verified `pi v1.10.0` binary:

```sh
cargo test -p mt-core --test agent_edit_conformance -- --ignored --nocapture
```

Observed output:

```text
running 1 test
test real_pi_v1_10_0_conforms_end_to_end_via_built_in_manifest ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 55.20s
```

The test exercises `AgentEditRuntime::new` end to end through `BUILT_IN_IMAGES`, install-hint discovery, Win32 `FrozenImage` namespace locking, suspended Job Object containment, exact Goal 28 argv (`--print --mode json --agent-dir <isolated> --no-session --no-tools --no-extensions --no-mcp --no-skills --no-prompt-templates --no-themes --no-context-files --no-approve --provider markturbo-inline --model conformance-model`), default-deny environment allowlist, and planted adversarial traps inside the run's own `home/.pi/agent/{models.json (!cmd hook), SYSTEM.md, APPEND_SYSTEM.md}` and `work/{AGENTS.md, CLAUDE.md}` across all 6 `(wire API × finish reason)` combinations:

| Scenario | Wire API | Stop condition | Lossless whitespace preserved / refusal | Planted hook ran | Planted context leaked | Tools sent | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Happy path | `openai-completions` | `"stop"` | Yes (`"  \tNEW body...\t  \n"`) | No | No | None | **PASS** |
| Truncated reply | `openai-completions` | `"length"` | Refused (`AgentEditError::AssistantStopped`) | No | No | None | **PASS** |
| Happy path | `openai-responses` | `response.completed` (`"stop"`) | Yes (`"  \tNEW body...\t  \n"`) | No | No | None | **PASS** |
| Truncated reply | `openai-responses` | `response.incomplete` (`max_output_tokens` → `"length"`) | Refused (`AgentEditError::AssistantStopped`) | No | No | None | **PASS** |
| Happy path | `anthropic-messages` | `end_turn` (`"stop"`) | Yes (`"  \tNEW body...\t  \n"`) | No | No | None | **PASS** |
| Truncated reply | `anthropic-messages` | `max_tokens` (`"length"`) | Refused (`AgentEditError::AssistantStopped`) | No | No | None | **PASS** |

Zero wire or flag mismatches found against Goal 28's `PiProfile` and `wire::decode_stream` contract.

## 2. Functional Live-Desktop GUI E2E Verification (Goals 25–28)

Exercised release `markturbo.exe` (`c8c41a5f440d8891e9dfaa16c9342b7c7eaf28ab1cc4dae7195fe113687e0016`, built from `5b4b6efdca`) on the live Windows 11 desktop using isolated temporary `MARKTURBO_DATA_DIR`, `MARKTURBO_CONFIG_DIR`, and synthetic workspace directories, driven through Windows UI Automation (UIA), real `SendInput` / mouse-hold pointer events, and visual `PrintWindow` screenshot inspection.

| Goal | Functional workflows & layout assertions verified live on Windows 11 | Result |
| --- | --- | --- |
| **Goal 24 Check 4** | Settings at `720×480` DIP (`918×647` outer px at 120 DPI) in **light** and **dark**: `choice_row` wraps `OpenAI Responses` cleanly onto line 2; **0 overflowing UIA controls**. | **PASS** |
| **Goal 25** | Synthetic workspace with `AGENTS.md`, `CLAUDE.md`, `.cursorrules`, and `.agents/skills/demo-skill/{SKILL.md, references/notes.md}`: Workspace home lists all 5 files; sidebar `Instructions & skills` groups `Project` (`.cursorrules`, `AGENTS.md`, `CLAUDE.md`, `demo-skill`) and `User` entries with harness attribution; `Ctrl+Shift+R` enters distraction-free full-screen reading exposing `reading-edit` and `reading-exit` with chrome hidden. | **PASS** |
| **Goal 26** | Invoking Translate from title menu opens one-use `ui/consent.rs` card; real 1.35 s pointer hold on `consent-send` dispatches 1 loopback request, renders non-destructive side-by-side bilingual reading pane (`bilingual-copy`, `bilingual-close`) preserving the fenced Rust block verbatim and keeping the source file byte-identical; `translation-cache.db` created in `MARKTURBO_DATA_DIR` with `translation_cache` table (`4 rows`); closing and re-invoking Translate opens the bilingual pane immediately from cache with **0 consent cards** and **0 network requests**. | **PASS** |
| **Goal 27** | Clicking `reading-edit` transitions from full-screen reading into editing; typing `MANUAL ` in `AGENTS.md`, switching to `CLAUDE.md` (verifying **no implicit auto-save** on tab switch), switching back to `AGENTS.md`, pressing `Ctrl+Z` (per-tab Undo across tab switch) restores original text; `Ctrl+Shift+Z` (Redo) + `Ctrl+S` (Explicit Save) commits `MANUAL # Project Instructions` atomically to disk. | **PASS** |
| **Goal 28** | Selecting line 3 (`"This is a verbose instruction paragraph about build hygiene and safety rules."`), pressing `Ctrl+Shift+E`, and invoking `agent-edit-tighten` opens `ui/consent.rs` disclosing real `pi.exe` path, verified SHA-256 `84d431913f858e8493d77455da540ab5dda8a95b27e1db65cf8cf28b6b64b35c`, full mandatory read-only argv, profile `pi 1.10.0`, selected byte count (`77 B`), and forwarding notice. Real pointer hold executes real `pi.exe v1.10.0` against the loopback mock server and renders the cold-struck removed text + warm proposed replacement inline diff (`agent-edit-accept`, `agent-edit-reject`). Verified: (1) **Reject** leaves buffer & file byte-identical; (2) **Accept** replaces only the selected span in memory without auto-saving (`AGENTS.md` on disk stays unchanged until explicit `Ctrl+S`), and `Ctrl+S` writes `"This is a concise instruction paragraph about build hygiene and safety rules."`; (3) **Full-file selection refusal** (`Ctrl+A` → `Tighten`) refuses before consent (`consent_open = False`) with diagnostic `"Inline agent editing is selection-scoped: it never replaces a whole document."`. | **PASS** |

### Live-desktop UI defect discovered and fixed during walkthrough

- **Finding (`crates/mt-app/src/ui/agent_edit.rs`):** In the docked right-hand inline agent field at `1360×860` DIP, the prompt bar's quick-action row (`Tighten` / `Rewrite` / `Translate` / `Surrounding section: off`), the Run + scope-hint row, the proposal keyboard hints row (`A`/`R`/`Esc`), and the proposal status line (`"Proposed change ready — accept it into the buffer or reject it. Nothing is saved."`) used non-wrapping flex rows, clipping the right edge (`"Surrounding s"`, `"by de"`, `"into the buf"`).
- **Fix:** Added `.flex_wrap()` to the action, Run/hint, and keyboard-hints rows and `.w_full().min_w(px(0.0))` / `.flex_1().min_w(px(0.0))` to `status(...)` in `crates/mt-app/src/ui/agent_edit.rs`, plus headless narrow-width wrap/overflow regression tests in `crates/mt-app/src/ui/agent_edit/wrap_tests.rs` covering Light and Dark schemes at `FIELD_MIN_W` (`352` pt) and tight stress width (`200` pt). Verified on live release binary (`c8c41a5f...`, `5b4b6efdca`) with **0 overflowing UIA elements** and via `mt.py check ci`.

## 3. Remaining Deferred ≥60 Hz / Motion Items (Tracked in Goal 24)

The active Windows 11 RDP session has `DwmFlush` capped at ~32 Hz (`31.22–31.29 ms` median) and `SPI_GETCLIENTAREAANIMATION = False` (OS reduced motion on). Functional workflows and layout were verified above, but **no frame-cost or spatial-motion item is claimed from this session**. All remaining ≥60 Hz / animation-enabled checks are tracked in unarchived [`docs/goals/24-gui-e2e-verification.md`](goals/24-gui-e2e-verification.md):

- **Goal 21 Done when 6 & Done when 7** (unarchived, pending in [`docs/goal-21-acceptance.md`](goal-21-acceptance.md)): ≤33 ms absolute frame-cost gate and eyes-on spatial motion walk-through at ≥60 Hz with OS Animation effects ON.
- **Goal 26 deferred motion item** ([Goal 24 §6](goals/24-gui-e2e-verification.md#6-deferred-60-hz-motion--frame-cost-checks-from-goals-2628)): bilingual pane synchronized scroll smoothness & visual polish at ≥60 Hz.
- **Goal 27 deferred frame-cost item** ([Goal 24 §6](goals/24-gui-e2e-verification.md#6-deferred-60-hz-motion--frame-cost-checks-from-goals-2628)): large-file typing frame-cost probe (`mt.py probe frame`) at ≥60 Hz.
- **Goal 28 deferred motion item** ([Goal 24 §6](goals/24-gui-e2e-verification.md#6-deferred-60-hz-motion--frame-cost-checks-from-goals-2628)): inline agent-edit spatial motion polish (proposal heat ignite/cool, consent filament charge) with Animation effects ON at ≥60 Hz.

Goals 26, 27, and 28 are archived under `docs/goals/archive/` with their status headers explicitly citing both the functional E2E evidence in this document and the remaining ≥60 Hz / motion tracking in Goal 24.

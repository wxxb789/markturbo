# Goal 28 — Inline Agent-Assisted Editing via Local Coding Agent CLI

Status: archived — merged in `1d3b2b5` (PR #157, 2026-12-16); upstream-verified `pi v1.10.0` conformance, `BUILT_IN_IMAGES` manifest entry, and functional live-desktop inline agent-edit E2E verified in [Goal 29 live-desktop evidence](../../goal-29-live-desktop-e2e.md); ≥60 Hz visual/motion polish tracked in [Goal 24](../24-gui-e2e-verification.md#6-deferred-60-hz-motion--frame-cost-checks-from-goals-2628)

**Prerequisite:** [Goal 27](27-direct-manual-editing-and-safe-save.md) accepted (reliable in-place editing, selection coordinates, per-tab Undo/Redo, dirty tracking, and atomic safe save in place).

**Contract Amendment:** **Satisfied** — the owner-approved narrow contract amendment to [`PRODUCT.md`](../../../PRODUCT.md) (Local-First And Model-Data Policy, Explicit Non-Goals, and 2026-12-15 Approval Record) and [`docs/architecture.md`](../../architecture.md) (one-use authorization & local read-only CLI adapter boundary) is committed alongside this refinement.

**Core Design:** [Goals 25–28 Core Design](../../design/goals-25-28-core-design.md).

## Purpose & Intended Advance

When reviewing an instruction file (`AGENTS.md`, `CLAUDE.md`, `.cursorrules`)
or a Skill (`SKILL.md` / `references/*`), developers frequently want to select
a single verbose or ambiguous paragraph or section and ask their local coding
agent (starting with a built-in, execution-free verified, read-only adapter for
the `pi` coding agent CLI) to rewrite, tighten, clarify, or translate just that
selection — then inspect the exact inline diff and accept or reject it before
anything touches the file.

MarkTurbo already owns the core building blocks for safe model-proposed edits:
`SourceSelection` UTF-16→byte-range mapping (`state/editor_bridge.rs`),
`RevisionProposal` / `RevisionHunk` validation (`mt-core::review::revision`),
`RevisionLedger` (`state/revision_ledger.rs` — tracking live byte ranges,
refusing stale writes if the user edited the touched span, and supporting exact
undo/reject), `mt-core::text_diff`, the Afterglow consent card
(`ui/consent.rs` + `state/manifest.rs`), and cold-struck / hot-proposed inline
diff decorations (`ui/revision.rs`, `ui/glow.rs`).

After this goal ships, a developer can:

1. **Select a strict proper sub-range (paragraph or section — never the entire
   file) and invoke an inline agent edit** with a quick action (`Tighten`,
   `Rewrite`, `Translate`) or brief custom instruction (selection-only by
   default, with an optional disclosed toggle for bounded enclosing-section
   read-only context).
2. **Approve one-use scope disclosure bound to the exact verified binary image
   identity and execute a built-in, read-only local CLI adapter** (starting
   with `pi` strictly in non-interactive stdin → stdout structured JSON print
   mode with all tools, extensions, MCP, skills, prompt templates, themes,
   context-file discovery, and session writes disabled, inside an isolated
   empty per-invocation temporary working directory and isolated agent config
   directory under a default-deny environment allowlist).
3. **Inspect the exact inline diff and explicitly Accept or Reject** —
   accepting replaces only the validated selected byte range in memory
   (preserving leading/trailing whitespace losslessly, dirtying the buffer
   without auto-saving, fully reversible via Undo); rejecting or pressing
   `Escape` leaves the document byte-identical and preserves any pre-existing
   dirty state untouched.

## Scope & Contracts

### 1. Narrow Adapter Seam, Selection Scope & Built-In `pi` Profile (`mt-core`)

- Define a vendor-neutral `AgentEditAdapter` boundary in `mt-core` (e.g.
  `mt-core::agent_edit`) with structured request/response types:
  - frozen `SourceSnapshot`, selected `ByteRange`, exact selected source bytes,
    optional bounded read-only surrounding context (default: **selection-only**;
    opt-in bounded enclosing section/neighboring block context disclosed by
    exact byte count), action kind (`Tighten`, `Rewrite`, `Translate`,
    `Custom`) + short user instruction;
  - returned replacement UTF-8 text (plus optional structured diagnostics).
- **Strict selection-scoped boundary (`PRODUCT.md` enforcement):**
  - Refuse both **empty selections** (`start == end`) and **full-file
    selections** (covering the entire document — e.g. `0..source.len()` or
    covering all non-whitespace document bytes) before opening consent or
    spawning any process, returning an explicit content-free diagnostic
    explaining that inline agent editing is strictly selection-scoped and never
    replaces a whole document.
- **Built-in verified read-only adapters only — arbitrary custom executables
  strictly out of scope:**
  - Do **not** accept arbitrary user-specified executables or free-form argv
    templates. Only built-in adapter profiles defined in `mt-core` are
    admissible.
  - Ship the built-in `pi` adapter profile backed by a **built-in trusted
    release manifest** of conformance-verified `pi` release images, with
    **mandatory, hard-coded, non-overridable read-only flags**:
    - `--print` (non-interactive print mode, process prompt and exit)
    - `--mode json` (structured JSONL event stream emitting `message_end` with
      `message.stopReason` and terminal `agent_settled`)
    - `--agent-dir <isolated_empty_agent_dir>` (overrides user config dir)
    - `--no-session` (ephemeral; do not write session files)
    - `--no-tools` (disable all built-in and extension tools)
    - `--no-extensions` (disable extension discovery and loading)
    - `--no-mcp` (disable MCP server connections and MCP tools)
    - `--no-skills` (disable skill discovery and loading)
    - `--no-prompt-templates` (disable prompt template loading)
    - `--no-themes` (disable theme discovery)
    - `--no-context-files` (disable `AGENTS.md`/`CLAUDE.md` discovery)
    - `--no-approve` (ignore any project-local trust files)
    - Any argv construction missing the profile's mandatory read-only flag set
      is **refused before spawn** by an invariant guard.
- **Lossless structured I/O framing (preserving leading/trailing whitespace):**
  - Because `pi` trims raw stdin even under `--mode json`, **JSON envelope
    framing** (not `--mode json` alone) is what preserves internal leading and
    trailing whitespace losslessly: transmit the request over **stdin** wrapped
    in a structured JSON envelope (encoding the exact `selection` string with
    JSON string escaping so leading/trailing spaces, tabs, and newlines survive
    verbatim; zero source text, prompt text, workspace paths, file paths, or
    secrets in argv).
  - Read `--mode json` JSONL stdout events incrementally and strictly validate
    `pi v1.10.0`'s exact JSONL wire schema:
    - Consume the **full** JSONL stream through the terminal `agent_settled`
      event (verifying `aborted != true`, and **never** stopping early on an
      intermediate `agent_end` event in case `pi` performs an internal retry).
    - On the final assistant `message_end` event (`message.role == "assistant"`),
      `message.stopReason` **MUST** equal `"stop"`; **refuse** `"length"`,
      `"error"`, `"aborted"`, or any missing/unknown `stopReason`, and refuse
      any stream missing a terminal `agent_settled` or assistant `message_end`
      event — **even when the process exits with code 0 and a parseable JSON
      replacement string is present**.
    - Extract the assistant's structured JSON replacement envelope
      (`{"replacement": "..."}` parsed strictly with explicit schema
      validation), preserving exact leading and trailing whitespace inside
      `replacement` without trimming or newline mangling. Fail closed on empty,
      truncated, or malformed JSON output without touching the buffer.

### 2. Execution-Free Pre-Launch Binary Trust Verification & Subprocess Isolation (`mt-core`)

Every invocation must pass **all** gates below **without executing any
candidate binary before consent** (fail closed with a structured, content-free
diagnostic if any gate fails):

1. **Canonical absolute path & executable-kind gate (discovery hint only):**
   - Known install locations (e.g. Windows `%LOCALAPPDATA%\mise\installs\pi\...`,
     `%USERPROFILE%\.local\bin\...`, `Program Files`, or POSIX equivalent) are
     **discovery hints only — never a trust boundary**.
   - Resolve the candidate binary to a canonical absolute regular-file path
     (`fs::canonicalize` + metadata check; reject relative, missing,
     directory, or non-executable paths).
   - Always refuse any binary located inside the opened workspace repository
     tree (prevents repository-planted trojan `pi.exe` hijacking).
   - **Refuse shell shims and shell interpreters unconditionally** (case-
     insensitive filename/extension check on both raw and canonical paths):
     `.cmd`, `.bat`, `.ps1`, `.vbs`, `.js`, `.wsf`, `cmd`, `cmd.exe`,
     `powershell`, `powershell.exe`, `pwsh`, `pwsh.exe`, `sh`, `bash`, `zsh`,
     `fish`, `dash`, `wsl`, `wsl.exe`.
2. **Execution-free pre-launch trusted binary identity verification:**
   - **Never spawn the candidate binary** for `--version` or `--help` probes
     before consent (in `pi v1.10.0`, `--help` initializes runtime/extensions
     before returning, which violates both provenance authentication and
     zero-spawn-before-consent).
   - Authenticate the binary image strictly through **execution-free
     verification against the built-in trusted release manifest**:
     - The built-in manifest binds each **exact image SHA-256 digest** (and,
       where signed releases exist, OS publisher / Authenticode signature
       verification **paired with** that exact verified image digest) strictly
       to one approved, conformance-verified `pi` profile version.
     - Do **not** accept an arbitrary user-supplied hash as a standalone trust
       source (which would circumvent the built-in-adapter-only policy), and do
       **not** accept publisher-only signature matching without exact verified
       `pi` profile version + digest binding. (Hermetic `mt-core` tests inject
       a test-only manifest under `#[cfg(any(test, feature = "test-support"))]`
       for deterministic compiled stubs.)
   - **Consent binding & platform-enforced verify-to-load image binding (no
     independent path re-hash-then-spawn):**
     - Bind the one-use `RequestAuthorization` / `ConsentCapability` grant to
       the exact verified **image identity** (canonical path + verified SHA-256
       digest + OS file object identity + approved manifest profile version),
       the exact **full argv**, and the **frozen request** (`SourceSnapshot`,
       `ByteRange`, disclosed bytes).
     - Enforce **platform-bound verification through OS image load** — do
       **not** re-hash a path and then spawn by path independently after
       closing the handle:
      - On **Windows** (primary target):
        1. open the candidate binary with read-only access and
           `FILE_SHARE_READ` only (disallowing write and delete sharing);
        2. compute SHA-256 directly from that open handle and verify it (plus
           Authenticode signature when required) against the built-in manifest
           and consent-bound identity;
        3. derive the canonical load path from the held handle via
           `GetFinalPathNameByHandleW`, and verify no path component is a
           reparse point or unstable volume alias;
       4. note that `QueryFullProcessImageNameW` returns only a path string
          and cannot by itself defeat an ancestor-directory swap to a
          same-named replacement; therefore prove **OS image-object identity**
          across `CreateProcessW` using one of two concrete, OS-provable Win32
          mechanisms (failing closed whenever proof is unavailable):
          - **Path 1 (OS-returned image handle identity):** launch with
            `DEBUG_ONLY_THIS_PROCESS | CREATE_NO_WINDOW` (still attached to
            the non-breakaway Job Object before any user code runs, e.g. via
            `CREATE_SUSPENDED` + Job attach + `ResumeThread` into the initial
            debug stop, or `PROC_THREAD_ATTRIBUTE_JOB_LIST` verified compatible
            with Job assignment), receive the initial
            `CREATE_PROCESS_DEBUG_EVENT`, inspect its OS-supplied `hFile`
            handle via **`GetFileInformationByHandleEx(FileIdInfo)`** comparing
            full `FILE_ID_INFO` (`VolumeSerialNumber` + 128-bit `FileId`) on
            both `hFile` and the pre-verified `FILE_SHARE_READ`-only handle
            (required for Windows 11 ReFS / Dev Drive 128-bit uniqueness; fail
            closed on any filesystem that cannot supply `FileIdInfo`), fail
            closed (`TerminateProcess`) if `hFile` is null, `FileIdInfo` is
            unavailable, or `FILE_ID_INFO` mismatches, and detach cleanly via
            `DebugActiveProcessStop` **only** after object identity matches;
            **or**
          - **Path 2 (complete frozen namespace proof):** open **every**
            ancestor directory component from the fixed volume root down to
            the leaf's parent with real sharing-checked access (e.g.
            `FILE_LIST_DIRECTORY` + `FILE_FLAG_BACKUP_SEMANTICS`, **never**
            metadata-only `0` access, so the OS actually enforces the
            delete-share lock) without `FILE_SHARE_DELETE` (verifying zero
            reparse points at every component and verifying volume identity)
            while holding the verified leaf open with `FILE_SHARE_READ` only
            (no write/delete share) across `CreateProcessW`
            (`CREATE_SUSPENDED | CREATE_NO_WINDOW`) + Job Object attachment,
            **or** load from a verified OS-protected non-user-writable
            directory (where non-elevated ancestor and leaf modification is
            blocked by OS ACLs);
       5. explicitly refuse (`TerminateProcess`, never `ResumeThread` / never
          detach into execution) and fail closed immediately whenever object
          identity or complete frozen namespace proof cannot be established.
      - On **Unix (non-primary / CI compatibility)**: note that `fexecve` binds
        only an inode and does **not** guarantee immutable bytes if the file is
        mutated in place. Require executing from a freshly verified immutable
        sealed image (e.g. Linux `memfd_create` verified and sealed with
        `F_SEAL_WRITE | F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_SEAL` before
        `fexecve`), and **fail closed** on any Unix platform where verified
        image immutability cannot be guaranteed (never silently downgrade to
        an unpinned path spawn or unsealed mutable inode).
3. **Isolated empty working directory & isolated `pi` user-config directory:**
   - Create a fresh, empty per-invocation scratch root under OS `$TEMP`
     (`tempfile::tempdir()`), cleaned up on drop, containing:
     - an empty `work/` subdirectory used as `Command::current_dir(...)` (never
       the user's workspace root or open document's directory);
     - an empty `agent-dir/` subdirectory passed via both `--agent-dir` and
       `PI_CODING_AGENT_DIR` so user-level `pi` config (`~/.pi/agent/models.json`
       which can execute arbitrary shell commands for credentials/headers, user
       `SYSTEM.md` / `APPEND_SYSTEM.md` which can inject undisclosed context,
       user extensions, and session stores) is completely unreachable.
   - Pass **no** workspace paths or document paths in argv or stdin.
   - Supply model/auth configuration into the isolated run **strictly without
     shell-command hooks** (e.g. a restricted non-command-executing auth/model
     config generated inside the per-invocation `agent-dir/` or explicit
     non-hook provider env var from the allowlist below, never reading the
     user's raw `models.json`).
4. **Direct argv + default-deny environment allowlist:**
   - Spawn directly via `std::process::Command::new(canonical_path)` with
     `Command::env_clear()` and an explicit **default-deny environment
     allowlist** containing only the minimal OS runtime variables required to
     run the binary (e.g. `SYSTEMROOT`, `WINDIR`, `COMSPEC`-excluded,
     `TEMP`/`TMP` pointed into the per-invocation scratch root, `PATH` minimal
     system root or omitted, `PI_CODING_AGENT_DIR` set to the isolated
     `agent-dir/`), plus only the explicit non-secret model selection /
     disclosed provider auth variable needed for that adapter run. Never
     inherit arbitrary host env vars, `MARKTURBO_*` overrides, or unrelated
     MarkTurbo credential-vault secrets.
5. **Hard resource bounds & race-free process-tree termination:**
   - Enforce an explicit wall-clock timeout (e.g. default 120 s, configurable
     in `mt-core` for deterministic short-timeout tests).
   - Enforce hard **stdout** and **stderr** byte caps (e.g. 2 MiB stdout /
     256 KiB stderr, configurable in `mt-core` for tests): read streams
     incrementally and **abort + kill the process tree immediately** once a cap
     is exceeded (never buffer unbounded output).
   - **Windows — pre-execution Job Object attachment (no post-spawn race):**
     - Create a Windows **Job Object** configured with
       `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and **without** breakaway flags
       (no `JOB_OBJECT_LIMIT_BREAKAWAY_OK` / `SILENT_BREAKAWAY_OK`).
     - Attach the child process to the Job Object **before any user-mode
       instruction executes** using **stable Rust** only (do **not** rely on
       nightly-only `CommandExt::spawn_with_attributes`):
       - either `CREATE_SUSPENDED | CREATE_NO_WINDOW` with
         `std::os::windows::process::ChildExt::main_thread_handle` →
         `AssignProcessToJobObject` → `ResumeThread` (terminating the
         suspended process and failing closed if `AssignProcessToJobObject`
         fails), **or**
       - direct Win32 `CreateProcessW` with `STARTUPINFOEXW` +
         `PROC_THREAD_ATTRIBUTE_JOB_LIST` (`UpdateProcThreadAttribute`) and
         `CREATE_NO_WINDOW` (`0x0800_0000`).
       If Job creation or attachment fails, fail closed immediately and never
       allow the child to run uncontained.
   - **Unix (Linux/macOS CI compatibility):**
     - Place the child in its own process group (`setsid` / `setpgid`) via
       `pre_exec` and send `SIGKILL` to `-pgid` on cancel/timeout/cap overflow.
       Document explicitly that Unix process-group kill terminates the child
       and all descendants remaining in that process group (descendants that
       independently call `setsid` are outside POSIX process-group scope).
6. **Post-run source-integrity & disk-stamp check (defense-in-depth):**
   - MarkTurbo never writes to disk automatically. Before presenting or
     applying a proposed replacement, re-verify the tab's `SourceSnapshot`
     (exact revision + unchanged selected bytes) **and** re-check the open
     file's `FileStamp` on disk (`mt-core::document::io`); if the buffer
     changed or the file was modified externally during the run, refuse
     automatic application and raise the conflict banner / stale notice.
7. **Per-approved-image real-`pi` conformance verification:**
   - Every release image digest listed in the built-in trusted release manifest
     must have recorded **real-`pi` conformance evidence** against that exact
     image (no open-ended unverified version range like `>= 1.10.0` and no
     silently skipped conformance check when adding a manifest entry):
     - run the conformance suite against that exact `pi` release image with a
       local loopback mock LLM HTTP server, proving `--agent-dir` +
       `PI_CODING_AGENT_DIR` + `--no-tools` + `--no-extensions` + `--no-mcp` +
       `--no-context-files` + default-deny env ignores planted user
       `~/.pi/agent/models.json` (including command hooks) and `SYSTEM.md`,
       that JSON envelope framing preserves leading/trailing whitespace
       end-to-end, and that JSONL `message_end` (`message.role == "assistant"`,
       `message.stopReason == "stop"`) and terminal `agent_settled`
       (`aborted != true`) parsing matches that exact `pi` image's wire schema.
   - Default `mt.py check ci` remains 100% hermetic and network-free via
     deterministic compiled stub executables, while the conformance harness
     records verified image digests in the manifest and fails closed for any
     unlisted binary digest.

### 3. Validated Selection Diff, Consent & Inline Review UI (`mt-app`)

- **One-use consent (`ui/consent.rs` + `state/manifest.rs`):**
  - Every inline agent edit requires explicit **one-use authorization** through
    the existing Afterglow hold-to-send consent card (`ConsentCapability` /
    `RequestAuthorization`) bound to the verified image identity/digest, full
    argv, and frozen selection request. Zero silent per-session trust bypasses,
    and **zero process execution before consent**.
  - Disclose on the consent card:
    - verified canonical executable path and verified image digest/identity;
    - built-in adapter profile (`pi` read-only) and its mandatory
      tool-disabling argv flags;
    - exact selected byte count (plus any opted-in bounded context byte count);
    - explicit notice that the local CLI may forward the disclosed bytes to a
      remote LLM.
  - Invoking with an empty selection, a full-file selection, or a
    missing/unverified/refused CLI displays a clear, content-free status
    diagnostic without opening the consent card or spawning any process.
- **Inline diff & Accept/Reject (`ui/revision.rs`, `ui/glow.rs`, `state/revision_ledger.rs`):**
  - Validate the returned replacement against the frozen `SourceSnapshot` and
    selected `ByteRange`, generating a selection-scoped proposal anchored to
    exact bytes (reusing `mt-core::text_diff` / `RevisionProposal` +
    `RevisionLedger` or an equivalent byte-checked single-span ledger).
  - Render inline diff decorations using Afterglow tokens (`ui::tokens`,
    `ui::motion`, `motion::Heat` for agent-proposed text: cold-struck removed
    text + hot proposed replacement) with accessible `Accept` and `Reject`
    controls (stable `.test_id(..)` + keyboard shortcuts).
  - **Accept:** replaces **only** the exact selected byte range in memory
    (preserving leading/trailing whitespace verbatim), preserves all
    surrounding bytes verbatim, marks the tab dirty without auto-saving to
    disk, and records cleanly in Goal 27's per-tab Undo/Redo stack.
  - **Reject:** leaves the buffer byte-identical and preserves its exact
    pre-existing dirty state (clean stays clean; an already-dirty buffer stays
    `dirty == true`).
- **Cancellation & Escape layering (`state/layer.rs`, `state/request.rs`):**
  - Track the in-flight CLI run in a `RequestSlot` bound to `(tab_id,
    SourceSnapshot)`.
  - Register inline-agent consent, in-flight wait, and active inline diff in
    `state/layer.rs`'s `LAYERS` stack: pressing `Escape` mid-flight cancels the
    request, kills the child process tree immediately, and discards any late
    output.
- **Architecture & size invariants:**
  - Keep every new/modified hand-written source and test file `<= 999 LOC`,
    `mt.py arch-metrics` clean (`oversized_files: []`,
    `state_to_ui_refs: []`), `mt-core` UI-free, and zero document content or
    secrets in error strings/logs.
- **Non-goals for Goal 28:** arbitrary custom user executables, free-form CLI
  templates, whole-file selection replacement, whole-repo agent prompts,
  shell/file-tool execution, silent session trust bypasses, pre-consent binary
  probing, multi-turn chat, automatic disk saves, or live-desktop visual/motion
  capture (Goal 29).
- **Reversible defaults:** Stop and report at once only if an irreversible or
  out-of-bounds decision arises. Otherwise take and report clean, reversible
  defaults (such as quick-action prompt templates, invocation shortcut chord
  chosen to avoid conflicts in `ROOM_KEYS`, default context-window byte cap,
  and JSON envelope field names).

## Basis for Acceptance (Done when)

Every item below is verified headlessly during the run with zero real LLM calls
and zero external network access, using deterministic compiled stub executables
(plus per-approved-image real-`pi` conformance evidence for every digest
shipped in the built-in trusted release manifest), and the final report pairs
each item with its exact command and result:

1. **Core adapter, execution-free binary-trust & subprocess-isolation tests pass (`mt-core`):**
    - **Positive path:** Deterministic compiled test stub (authorized via
      execution-free pinned SHA-256 digest in test trust policy) proves:
      - structured JSON stdin-only payload delivery (zero source bytes or prompt
        bytes in argv) and exact `pi v1.10.0` `--mode json` JSONL wire schema
        parsing (assistant `message_end` with `message.stopReason == "stop"`
        consumed through terminal `agent_settled` with `aborted != true`,
        ignoring intermediate `agent_end` retries);
     - exact **leading and trailing whitespace preservation** (spaces, tabs,
       leading/trailing `\n`) through the JSON envelope round-trip;
     - all mandatory read-only flags present in argv (`--print`, `--mode json`,
       `--agent-dir`, `--no-session`, `--no-tools`, `--no-extensions`,
       `--no-mcp`, `--no-skills`, `--no-prompt-templates`, `--no-themes`,
       `--no-context-files`, `--no-approve`);
     - isolated empty temp `current_dir` distinct from the workspace root AND
       isolated empty `PI_CODING_AGENT_DIR` / `--agent-dir` distinct from the
       host user's `~/.pi/agent`;
     - **default-deny env allowlist** verified by injecting sentinel host env
       vars (including `MARKTURBO_*` and unrelated secret env vars) in the
       parent and asserting the stub sees none of them;
     - clean exit handling with exact replacement extraction.
   - **Mandatory negative / denial / refusal tests (all fail closed with zero
     spawn before consent and content-free diagnostics):**
     - **Zero-spawn on verification refusal & consent cancel:** a stub that
       writes a sentinel file on any execution proves it is **never executed**
       during discovery/verification refusal or when consent is cancelled;
     - **Post-verification / consent-to-launch TOCTOU image swap:**
       1. authorize a verified stub binary, replace its bytes on disk between
          consent and launch, and assert launch fails closed with zero
          execution of the swapped binary;
      2. **post-verification same-path different-object & namespace mismatch
        refusal (real Win32 boundary):** on Windows, exercise the **actual
        Win32 verification boundary** (not merely a mocked return value):
        (a) a real reparse-point / path-component refusal, and (b) a real
        **same-path, different-object** test using real files/handles (e.g. a
        real temp-directory swap / real
        `GetFileInformationByHandleEx(FileIdInfo)` `FILE_ID_INFO`
        (`VolumeSerialNumber` + 128-bit `FileId`) comparison against
        `CREATE_PROCESS_DEBUG_EVENT.hFile`, or proving the real
        `FILE_LIST_DIRECTORY` ancestor directory handles without
        `FILE_SHARE_DELETE` block ancestor-directory rename/swap across
        `CreateProcessW`), confirming any object mismatch or unprovable
        `FileIdInfo` identity is refused via `TerminateProcess` with zero
        user-code execution;
      3. **post-verification in-place content mutation refusal:** prove
         Windows `FILE_SHARE_READ`-only handle locking rejects in-place write
         and delete/rename mutations until image load completes, and on Unix
         prove sealed-image immutability (or fail-closed refusal on platforms
         where verified immutability cannot be guaranteed) blocks in-place
         content mutation after verification;
     - refuses any invocation missing a mandatory tool-disabling flag or
       attempting an out-of-scope custom executable;
     - refuses untrusted, tampered (SHA-256 mismatch), arbitrary user-supplied
       non-manifest hash, publisher-only unpinned binary, invalid-signature, or
       workspace-planted binaries before spawning;
     - refuses `.cmd`, `.bat`, `.ps1`, `.vbs`, `.js`, `.wsf` shims and shell
       interpreters (`cmd.exe`, `powershell.exe`, `pwsh`, `sh`, `bash`, `wsl`)
       before spawning;
     - refuses missing, relative, directory, or non-executable paths;
     - refuses **empty selections** and **full-file selections** before opening
       consent or spawning;
     - **Race-free process-tree kill:** enforces wall-clock timeout and
       terminates both child and sleeping grandchild processes (on Windows via
       pre-execution non-breakaway Job Object attachment — plus a unit test
       verifying failure to attach fails closed without resuming the process;
       on Unix via process-group `SIGKILL` for descendants in the process
       group);
     - aborts and kills the process tree immediately on stdout byte-cap
       overflow and on stderr byte-cap overflow without unbounded buffering;
     - **Exact `pi v1.10.0` JSONL wire-schema refusal tests:** stubs emitting
       the `pi v1.10.0` JSONL wire format with **exit code 0** and a **valid,
       parseable JSON replacement string** are **refused cleanly** (zero buffer
       mutation) for each of:
       - assistant `message_end` with `message.stopReason == "length"`
         (truncation);
       - assistant `message_end` with `message.stopReason == "error"` or
         `"aborted"`, or terminal `agent_settled` with `aborted == true`;
       - missing terminal `agent_settled` or missing assistant `message_end`
         (including a stream that ends after an intermediate `agent_end` without
         `agent_settled`);
     - handles non-zero exit status, malformed/empty JSON stdout, and invalid
       UTF-8 cleanly without mutating source or leaking source bytes into error
       messages/logs;
     - rejects proposal application when `SourceSnapshot` changed or when the
       backing file's `FileStamp` changed externally on disk during the run.
    - **Per-approved-image real-`pi` conformance evidence:** for every `pi`
      release image digest shipped in the built-in trusted manifest, run and
      record the real-`pi` conformance check against a local loopback mock HTTP
      server (proving planted `~/.pi/agent/models.json` & `SYSTEM.md` are
      ignored, JSON envelope framing preserves leading/trailing whitespace, and
      JSONL `message_end` `message.stopReason` and terminal `agent_settled`
      parsing matches that exact image); record the
      exact verified image SHA-256 digest(s) and command output in the final
      report while keeping default `mt.py check ci` 100% hermetic.
2. **Headless inline agent-edit UI, consent & cancellation tests pass (`mt-app`):**
   - `nsh_testing::Headless` tests (selecting controls via stable `.test_id(..)`
     and accessible labels, backed by deterministic stub binary) prove:
     - invoking with an empty selection, a **full-file selection**, or a
       denied/unverified/unconfigured CLI shows a clear content-free diagnostic
       without opening consent or spawning any process;
     - invoking on a strict proper selection opens `ui/consent.rs` disclosing
       the verified canonical binary path + image digest/identity, built-in
       `pi` profile + mandatory tool-disabling argv flags, exact selected byte
       count (and context bytes when enabled), and remote-LLM forwarding
       notice; cancelling consent spawns **zero** processes (verified by
       sentinel check) and leaves the buffer untouched;
     - approving one-use consent runs the stub and renders the inline diff
       (cold-struck removed text + hot proposed replacement); a second run
       requires fresh one-use consent (no silent session trust bypass);
     - `Accept` replaces **only** the selected byte range (preserving leading
       and trailing whitespace losslessly and keeping all surrounding bytes
       verbatim), marks the tab dirty without writing to disk, and supports
       exact `Mod+Z` Undo (integrating with Goal 27's per-tab Undo/Redo);
     - `Reject` leaves the buffer byte-identical and preserves its exact
       pre-existing dirty state (verified for both an initially clean tab
       staying `dirty == false` and an initially dirty tab staying
       `dirty == true`);
     - editing the selected range (or modifying the file on disk) while the
       stub is blocked refuses application cleanly with a stale/conflict
       notice;
     - pressing `Escape` mid-flight cancels the request, terminates the stub
       process tree, and discards any late output.
3. **Workspace & architecture gates pass:**
   - `uv run --locked --project .harness .harness/mt.py check ci` exits `0`
     (`GATE: PASS`), including
     `ui::motion::tests::ui_durations_and_beziers_are_tokenized`.
   - `uv run --locked --project .harness .harness/mt.py arch-metrics` exits `0`
     with empty `oversized_files` and `state_to_ui_refs`.
   - Explicit physical line-count check over all added and modified
     hand-written source and test files confirms every file is `<= 999 LOC`.
   - `docs/architecture.md` slice map stays accurate for any added/updated
     agent-edit modules.
4. **Deferred live-desktop verification recorded, not faked:**
   - Live-desktop visual/motion checks on Windows 11 x64 are recorded as
     pending for Goal 29, never claimed from headless stub runs.

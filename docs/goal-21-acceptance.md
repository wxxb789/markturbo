# Goal 21 implementation and acceptance record

Contract: [Apple-grade motion](goals/21-apple-grade-motion.md).

## Lane status

| Lane | Scope | State |
| --- | --- | --- |
| 21-B | Layout stability (WebView status, Compare, cards, sidebar) | merged in `c909b91` (PR #120) |
| 21-E | Frame-time probe and the `before` baseline | probe landed in `a6f6d46` (PR #122); live `before`/`after` capture remains deferred to [Goal 24](goals/24-gui-e2e-verification.md) |
| 21-D | Editor retention | merged in `4b94739` (PR #123); language re-key closed 2026-12-09 |
| 21-A | Emission (`glow.rs`, `motion.rs` Heat, rail dot, stale drain) | merged in `cc46964` (PR #124) |
| 21-C | Pointer and keyboard motion (sidebar, prims, titlebar) | merged in `a305277` (PR #125) |

Subsequent integrated `main` refactors ahead of the Goal 24 verification
attempt below: `8a24128` (PR #126), `850eef4` (PR #127) and `2ee7044` (PR #128).
Goal 21 Done when 6 (frame-cost gate) and Done when 7 (desktop walk-through)
stay **pending**; [Goal 21](goals/21-apple-grade-motion.md) and
[Goal 24](goals/24-gui-e2e-verification.md) stay unarchived.

## Frame-cost gate (Done when 6, amendments 3 and 5)

The instrument is `crates/mt-app/src/frame_probe.rs`, documented in
[verification.md](verification.md#frame-time-probe-goal-21-lane-21-e). It is
inert unless `MT_FRAME_PROBE=1`, and it reports the interval between display
frames presented inside each animation's own window, per scenario, over 20
triggers each: never pooled across scenarios. The fixture is the committed
`fixtures/perf/large-10k.md` (10,000 lines) opened in Split.

```sh
cargo build --release --locked -p mt-app --bin markturbo
uv run --locked --project scripts scripts/mt.py probe frame
```

### Probe run, 2026-12-08: environment-blocked, not a baseline

The probe ran end to end twice on release builds of this change
(`ff3b92f25c82889b66ff9b5bd363d12abb7ff22e487d59ea21b9777e4330ab24` and
`40d8366c2cb1fff2e54b90138bb80e9eb7ccd3a821d28974ab2275a3092aa50f`, the latter
the table below), opened `fixtures/perf/large-10k.md` (10,000 lines, Split, wide
layout), and presented frames: every scenario closed 20 of 20 windows with
`presented: true` both times.

|Scenario|Windows|Frames|p50 ms|p95 ms|max ms|First frame p95 ms|
|---|---:|---:|---:|---:|---:|---:|
|banner-reveal|20/20|73|63.04|95.01|96.59|78.60|
|sidebar-collapse|20/20|56|86.97|98.94|99.50|79.31|
|sidebar-expand|20/20|48|93.22|100.68|102.38|107.72|
|card-enter|20/20|72|86.86|99.99|104.72|65.70|
|card-exit|20/20|48|89.37|98.56|99.49|99.46|

These are **not** the `before` baseline. On the same session, 80 consecutive
`DwmFlush` waits returned a median of 93.09 ms (p95 95.32 ms, max 95.72 ms): the
remote-desktop session composes at ~10.7 Hz, so every animation is presented a
whole session refresh apart whatever the app costs. The numbers above measure
that clock, not the product; comparing the gate against them would fail every
scenario trivially and misstate the build. Two runs on the same session agreed
on that cadence (p50 76–93 ms and 63–93 ms), which is the point: the spread
follows the session, not a code change. The capture is deferred, not faked.

Host facts: Windows 11 x64, session `rdp-sxs261109300#0` (remote desktop),
`RemoteDesktop_SuppressWhenMinimized` unset (the known condition in
[verification.md](verification.md) under *Running native acceptance*; setting it
does not help a disconnected client, which is this session's state). The runner
now runs that composition measurement itself and refuses this session before
launching the probe, so repeating the run needs a presenting desktop.

That run proves the enabled sweep executes: 20 triggers per scenario, 20 of 20
windows each, and the report written. It does not prove the disabled/off path
(unit-tested through `enabled_report_path_from`), and it is not a frame-cost
measurement: the probe's clock is the compositor-paced frame tick, not DXGI
`Present` completion, so a run only counts once the runner's `DwmFlush`
preflight accepts the desktop. Only honest frame numbers are missing, and they
need a desktop that composes at its display's rate.

### `before` and `after`: pending

#### Goal 24 live-desktop execution, 2026-12-08 (Check 5 PASS; Checks 1–2 measured on active ~32 Hz RDP — relative p95 PASS, absolute >33 ms FAIL; Checks 3–4 partial with `720×480` Settings overflow & reduced-motion host state)

Host: `CPC-lhan-AWGGLB`, `Windows NT 10.0.26300.0` (Windows 11 x64, 125% /
120 DPI), session `rdp-sxs26110...` (ID 2, active restored RDP),
`RemoteDesktop_SuppressWhenMinimized` unset,
`SPI_GETCLIENTAREAANIMATION = False` (Windows Visual effects → Animation
effects was **off**, so `reduce_motion()` was active during this session).

**Entry condition (`DwmFlush` preflight, 80 waits):**

- At task start (`quser` IDLE `.`): **median 31.23 ms, p95 32.66 ms, max
  34.41 ms** (~32 Hz active RDP composition).
- When the RDP client went idle during builds (`quser` IDLE 15–31,
  `GetForegroundWindow() == 0`), `DwmFlush` dropped to **93.34 ms median**
  (~10.7 Hz) and `mt.py probe frame` refused with BLOCKED (`93.49 ms > 33 ms`).
- After the owner restored the RDP desktop window to foreground (`quser` IDLE
  `.`, `GetForegroundWindow() == 8062372`), `DwmFlush` returned to **median
  31.24 ms, p95 31.62 ms, max 31.93 ms** (~32 Hz). Both `mt.py probe frame`
  preflights accepted this session (`composition median 31.29 ms` for `before`
  and `31.23 ms` for `after`).

**Check 5 — Large-document performance probes (Done when 6 first half): PASS**

Measured on integrated `HEAD` `2ee7044d31d720c056eb36f0b06184d5da896544` with
`--profile release`:

- `cargo test --profile release -p mt-core --test performance -- --nocapture`:
  **PASS** (`2 passed; 0 failed; 3 ignored`, wall time **8.65 s**:
  `parses_a_10k_line_document_quickly`, `repeated_edits_do_not_accumulate_cost`).
- `cargo test --profile release -p mt-core --test performance -- --ignored --nocapture`:
  **PASS** (`3 passed; 0 failed; 2 filtered out`, wall time **161.24 s**:
  `a_huge_document_is_slow_enough_to_require_background_parsing`,
  `parses_a_100k_line_document_in_bounded_time`,
  `the_engine_adds_no_superlinear_overhead_over_the_parser`).

**Checks 1 & 2 — Frame-cost gate (`before` and `after`): MEASURED ON ~32 Hz RDP (p95 regression check PASS 5/5; absolute ≤33 ms ceiling FAIL 5/5; also note `SPI_GETCLIENTAREAANIMATION = False`)**

Both release executables were built (`cargo build --release --locked -p mt-app --bin markturbo`):

- `before` baseline (`a6f6d467d1799c9b60e11644c697f92d221a1c76`, PR #122):
  `markturbo.exe` SHA-256
  `c351b0c9ffbef088bd6ac9819abc71a7d0a4e9e96e705cabb1e6d0dcfff2e1f0`,
  composition median `31.29 ms`, `layout: wide`, `window_pt: [1280, 800]`,
  `document: 10000 lines, view: split`, `presented: true`, `incomplete: 0`,
  `intervals: 615`.
- `after` integrated head (`2ee7044d31d720c056eb36f0b06184d5da896544`, PR #128):
  `markturbo.exe` SHA-256
  `b8ff82c34387d929d880a2dc10f98d24ecb369420ee3de9dca8e22c7ba10613d`,
  composition median `31.23 ms`, `layout: wide`, `window_pt: [1280, 800]`,
  `document: 10000 lines, view: split`, `presented: true`, `incomplete: 0`,
  `intervals: 618`.

**`before` (`a6f6d46`, 2026-12-08, `CPC-lhan-AWGGLB`, ~32 Hz active RDP, `reduce_motion() = true`):**

| Scenario | Windows | Frames | p50 ms | p95 ms | max ms | First frame p50 / p95 / max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `banner-reveal` | 20/20 | 163 | 31.26 | 32.00 | 33.96 | 18.83 / 24.56 / 24.76 |
| `sidebar-collapse` | 20/20 | 130 | 30.80 | 36.98 | 38.53 | 29.05 / 52.34 / 53.00 |
| `sidebar-expand` | 20/20 | 125 | 31.22 | 35.38 | 41.24 | 45.29 / 53.47 / 56.49 |
| `card-enter` | 20/20 | 161 | 31.22 | 31.83 | 40.97 | 16.76 / 25.18 / 25.65 |
| `card-exit` | 20/20 | 136 | 31.09 | 31.72 | 36.09 | 23.44 / 31.86 / 32.31 |

**`after` (`2ee7044`, 2026-12-08, `CPC-lhan-AWGGLB`, ~32 Hz active RDP, `reduce_motion() = true`):**

| Scenario | Windows | Frames | p50 ms | p95 ms | max ms | First frame p50 / p95 / max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `banner-reveal` | 20/20 | 161 | 31.24 | 32.07 | 37.59 | 19.04 / 24.72 / 32.52 |
| `sidebar-collapse` | 20/20 | 128 | 30.86 | 34.94 | 37.99 | 43.25 / 51.87 / 53.65 |
| `sidebar-expand` | 20/20 | 126 | 31.21 | 34.36 | 37.51 | 43.65 / 51.58 / 51.99 |
| `card-enter` | 20/20 | 163 | 31.23 | 31.84 | 37.78 | 19.92 / 24.86 / 25.91 |
| `card-exit` | 20/20 | 140 | 31.15 | 31.69 | 33.79 | 21.54 / 29.18 / 29.37 |

**Per-scenario gate comparison (never pooled):**

| Scenario | `before` p95 | `after` p95 | Delta (`after − before`) | `after p95 ≤ before p95 + 1 ms` | `after` max ms | `after max ≤ 33 ms` | Gate verdict |
| --- | ---: | ---: | ---: | --- | ---: | --- | --- |
| `banner-reveal` | 32.00 | 32.07 | +0.07 ms | PASS | 37.59 | **FAIL** | **FAIL** |
| `sidebar-collapse` | 36.98 | 34.94 | −2.04 ms | PASS | 37.99 | **FAIL** | **FAIL** |
| `sidebar-expand` | 35.38 | 34.36 | −1.02 ms | PASS | 37.51 | **FAIL** | **FAIL** |
| `card-enter` | 31.83 | 31.84 | +0.01 ms | PASS | 37.78 | **FAIL** | **FAIL** |
| `card-exit` | 31.72 | 31.69 | −0.03 ms | PASS | 33.79 | **FAIL** | **FAIL** |

Interpretation and why Done when 6 stays **pending**:

1. **Relative regression bound (`after p95 ≤ before p95 + 1 ms`) passes on all
   5 scenarios** (`−2.04 ms` to `+0.07 ms`), and `first_frame_ms` p95 also
   remained within noise (`−2.68 ms` to `+0.16 ms`).
2. **Absolute ceiling (`no frame > 33 ms inside an after-build animation
   window`) fails on all 5 scenarios** (`33.79–37.99 ms`, with `before` also at
   `33.96–41.24 ms`). On this active RDP session the compositor itself runs at
   ~32 Hz (~31.25 ms nominal refresh), leaving only ~1.75 ms of jitter headroom
   below 33 ms, so ordinary ~2–6 ms frame/compositor jitter pushes single
   frames over 33 ms in both builds.
3. **Host reduced-motion state (`SPI_GETCLIENTAREAANIMATION = False`):** Windows
   had Animation effects turned off on this RDP session, meaning the probe
   exercised the reduced-motion fallback paths rather than the full spatial
   animations (`ENTER_MS` scale/rise, sidebar slide/fade).

Closing Done when 6 requires re-running `before` and `after` on a ≥60 Hz
presenting display (~16.7 ms refresh) with OS Animation effects **on**
(`SPI_GETCLIENTAREAANIMATION = True`).

**Checks 3 & 4 — Live release walk-through and `720×480` floor: PARTIAL / FAIL (1 `720×480` Settings overflow defect + OS Animation effects off)**

Exercised the live release `markturbo.exe` (`2ee7044`, SHA-256
`b8ff82c34387d929d880a2dc10f98d24ecb369420ee3de9dca8e22c7ba10613d`) on the
active foreground desktop via Windows UIA, real `SendInput` keyboard/pointer
events, and `PrintWindow` captures visually inspected at both `720×480` DIP
(`900×600` px) and `1920×1080` DIP (`2400×1350` px) in both `light` and `dark`
appearances (`en-us`).

- **Observed & visually verified on the live release window (under host
  `SPI_GETCLIENTAREAANIMATION = False`, i.e. OS reduced motion active):**
  - **Window minimum size (`720×480` DIP):** **PASS** (light & dark). Requesting
    `400×300` DIP via `SetWindowPos` (with `WM_GETMINMAXINFO` active) clamped
    the client area to `900×600` px (`720×480` DIP at 120 DPI).
  - **`720×480` floor & overflow audit (light & dark):**
    - Welcome, Edit, Split, Preview, Title Menu, Compatibility Preview (Split),
      Agent Context, Conflict banner, Compare panel (inside the field with
      `Difference 1 of 3` + `J`/`K` stepper), Close-without-saving Guard card
      (clamped with margins & scrim), Sidebar overlay (`Ctrl+B` at `720×480`,
      no label clipping), Consent card (clamped with margins), and Review
      result panel: **PASS** — zero overflowing UIA elements and visually
      verified in both light and dark.
    - **Settings `Wire format` choice row: FAIL at `720×480` (light & dark).**
      `choice_row` (`crates/mt-app/src/ui/settings.rs`) uses a non-wrapping
      `.flex_row()`, so `OpenAI Responses`
      (`settings-provider-openai-responses`) overflows past the `918 px` window
      right edge (`x = 854..1024 px`) and is clipped at `720×480` in both
      light and dark modes (fits cleanly at `1920×1080`).
  - **Settings Base URL 2-line reserved slot (`720×480`, light & dark):**
    **PASS.** Setting Base URL from empty → invalid (`http://example.com/v1`) →
    valid (`https://api.example.com/v1`) kept `settings-model` at identical
    `top = 491, bottom = 511` (`0 px` shift).
  - **Consent hold filament under reduced motion (`720×480`, light & dark):**
    **PASS (reduced-motion discrete steps observed).** Holding the real pointer
    on `consent-send` visibly displayed the discrete `1/3` step progress inside
    the Send button (`SPI_GETCLIENTAREAANIMATION = False`) and dispatched the
    Review request on full hold to the loopback server, opening the Review
    panel with questions in both light and dark.
  - **Sidebar collapse/expand (`Ctrl+B`), Guard card (`Ctrl+W`), Conflict
    banner + Compare panel, Clean external reload + `"Updated from disk"`
    status notice (`720×480` & `1920×1080`, light & dark):** functional state
    transitions and static layout verified; `Ctrl+B` overlaid the sidebar at
    `720×480` and collapsed/pushed at `1920×1080`.
- **Remaining PENDING / FAIL items before Done when 7 can pass:**
  - **Fix `720×480` Settings overflow** in `choice_row` (`Wire format`).
  - **Re-run walk-through with Windows Animation effects ON
    (`SPI_GETCLIENTAREAANIMATION = True`) at ≥60 Hz** with human eyes-on
    confirmation of real-time easing, timing, and interruption retargeting for
    all 18 motion classes (including continuous 900 ms filament charge/cool,
    1200 ms stale drain, 90 ms / 1260 ms heat ignite/cool, 360 ms camera glide,
    recovery row 150 ms slide, divider slide, file drag-and-drop drop screen,
    clean-reload 6 px slip, and CJK font disclosure stability during active
    download/apply).
  - Note: `mt.py visual` (`ordinary-edit` cell) failed with
    `ORDINARY_EDIT_DOCUMENT_NOT_OPEN` on this run and was not used as a
    substitute for the Goal 24 walk-through.

Done when 6 stays pending until both number sets exist and each scenario passes
its own comparison: after `p95 ≤ before p95 + 1 ms`, and no frame above 33 ms
inside an after-build animation window. Done when 7 stays pending until the
live foreground desktop walk-through and `720×480` floor pass completely.

#### Goal 24 re-verification on integrated post-Goal-28 head, 2026-12-16 (Check 5 PASS; `720×480` Settings overflow CLOSED; Checks 1–2 remain RDP ~32 Hz composition-capped & `SPI_GETCLIENTAREAANIMATION = False`)

Host: Windows 11 x64 (`10.0.26300`, 125% / 120 DPI), active restored RDP
session (`quser` STATE `Active`), `SPI_GETCLIENTAREAANIMATION = False` (OS
reduced motion active).

**Entry condition (`DwmFlush` preflight, 80 waits):**

- Median **31.27 ms**, p95 **31.98 ms**, max **32.38 ms** (~32 Hz RDP refresh).
  Passes `mt.py probe frame`'s `< 33 ms` preflight guard, but remains an
  RDP-throttled ~32 Hz clock (~31.25 ms nominal refresh) rather than a ≥60 Hz
  local display refresh.

**Check 5 — Large-document performance probes (Done when 6 first half): PASS**

Measured on integrated post-Goal-28 head (`1d3b2b54`, `--profile release`):

- `cargo test --profile release -p mt-core --test performance -- --nocapture`:
  **PASS** (`2 passed; 0 failed; 3 ignored`, wall time **4.32 s**).
- `cargo test --profile release -p mt-core --test performance -- --ignored --nocapture`:
  **PASS** (`3 passed; 0 failed; 2 filtered out`, wall time **105.12 s**).

**Check 2 — Frame-cost gate on `main` (`1d3b2b54`) and post-manifest build (`c8f98735` from pre-commit `1d3b2b54` + `BUILT_IN_IMAGES` manifest update): MEASURED ON ~32 Hz RDP (not a ≥60 Hz gate pass)**

Run 1 — `main` `1d3b2b54` (`markturbo.exe` SHA-256
`1c3907d28cdcb9133e84dbbe90760cd632868b5c1f1150a582cc9c4b0710216e`, composition
median `31.22 ms`, `layout: wide`, `window_pt: [1280, 800]`, `document: 10000
lines, view: split`, `presented: true`, `incomplete: 0`, `intervals: 629`):

| Scenario | Windows | Frames | p50 ms | p95 ms | max ms | First frame p50 / p95 / max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `banner-reveal` | 20/20 | 165 | 31.27 | 31.82 | 33.52 | 15.28 / 25.42 / 26.16 |
| `sidebar-collapse` | 20/20 | 138 | 30.74 | 35.56 | 37.40 | 19.21 / 35.21 / 41.15 |
| `sidebar-expand` | 20/20 | 128 | 31.18 | 32.02 | 37.40 | 44.29 / 52.98 / 53.12 |
| `card-enter` | 20/20 | 160 | 31.23 | 31.89 | 41.84 | 21.65 / 27.80 / 32.85 |
| `card-exit` | 20/20 | 138 | 31.24 | 32.01 | 32.91 | 21.76 / 25.79 / 26.54 |

Run 2 — Post-manifest release build built from `1d3b2b54` plus the `pi v1.10.0`
`BUILT_IN_IMAGES` manifest entry (prior to the subsequent `ui/agent_edit.rs`
wrap fix in `5b4b6efd`; `markturbo.exe` SHA-256
`c8f987350d6ad8a1ffe435d875cf37f0ca842728aaeca0c546c318a67fa2f588`, composition
median `31.29 ms`, `layout: wide`, `window_pt: [1280, 800]`, `document: 10000
lines, view: split`, `presented: true`, `incomplete: 0`, `intervals: 619`):

| Scenario | Windows | Frames | p50 ms | p95 ms | max ms | First frame p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `banner-reveal` | 20/20 | 161 | 31.20 | 32.24 | 41.55 | 27.77 |
| `sidebar-collapse` | 20/20 | 138 | 30.40 | 38.26 | 40.24 | 45.60 |
| `sidebar-expand` | 20/20 | 125 | 31.10 | 32.36 | 38.55 | 56.44 |
| `card-enter` | 20/20 | 162 | 31.09 | 33.14 | 45.29 | 26.02 |
| `card-exit` | 20/20 | 117 | 31.04 | 32.39 | 34.35 | 94.77 |

Honest assessment (why Goal 21 Done when 6 and Goal 24 remain **pending**):

- On Run 1 (`1d3b2b54`), all 5 scenarios remain within the relative `before`
  p95 regression bound (`banner-reveal` −0.18 ms, `sidebar-collapse` −1.42 ms,
  `sidebar-expand` −3.36 ms, `card-enter` +0.06 ms, `card-exit` +0.29 ms vs.
  `a6f6d46` `before`).
- On Run 2 (`c8f98735`), two scenarios **exceed** the relative `before` p95
  + 1 ms bound (`sidebar-collapse` 38.26 vs. 36.98 ms = **+1.28 ms**;
  `card-enter` 33.14 vs. 31.83 ms = **+1.31 ms**), and `card-exit` shows an
  elevated `first_frame_ms` p95 of **94.77 ms** (3 skipped ~32 Hz compositor
  ticks on RDP). Because Run 2 only changed a static byte slice in
  `mt-core::agent_edit::trust`, this run-to-run variance further illustrates
  that ~32 Hz RDP composition jitter corrupts the frame-cost signal.
- However, the active RDP compositor is capped at ~32 Hz (`DwmFlush` median
  `31.22–31.29 ms`), leaving <1.8 ms of jitter headroom under the 33 ms absolute
  ceiling, so 4/5 scenarios on Run 1 (`33.52–41.84 ms`) and 5/5 scenarios on
  Run 2 (`34.35–45.29 ms`) exceed 33 ms on single frames. Furthermore,
  `SPI_GETCLIENTAREAANIMATION` was `False`, so full spatial animations were
  substituted by reduced-motion fallbacks.
- Goal 21 Done when 6 and Done when 7 therefore stay **pending** (and Goal 21
  and Goal 24 stay **unarchived**) until measured on a ≥60 Hz presenting
  display with OS Animation effects enabled.

**Check 4 — `720×480` Settings overflow defect: CLOSED (PASS in light & dark)**

- Re-verified on the live release window at `720×480` DIP (`900×600`+ client /
  `918×647` outer px at 120 DPI) in both **light** and **dark** modes via UIA
  bounding-box audit and visual screenshot inspection (`PrintWindow`):
  `choice_row` `.flex_wrap()` (landed in `9584a34`, PR #131) wraps `OpenAI
  Responses` cleanly onto a second line with **0 overflowing UIA controls** in
  both appearances.

## Detection coverage

Not a substitute for the numbers above: the probe's window bookkeeping (a
window closing on its first post-duration frame, a window with no frame
reporting `null`, scenarios never pooled, the nearest-rank percentile, the 20
triggers per scenario, the window = motion token) is unit-tested in
`crates/mt-app/src/frame_probe.rs`; the report summarizer that refuses a BLOCKED
or non-presenting run is `probe.frame_probe_summary` with tests in
`scripts/tests/test_probe.py`.

## Lane 21-D: editor retention (Done when 5)

The window is no longer re-keyed by the layout breakpoint or by the language.
A breakpoint is a value the mounted shell reads
(`Layout::of(shell::client_width_now())`); the rail is the only surface keyed
by it. The language is a memo over `settings.language`: the rail re-keys on
`(layout, language)` and the other copy-bearing surfaces are rebuild regions
bound to it (`copy_region`, `ui/shell.rs`), while the shell, the stage and the
mounted editor stay. Crossing 1040 or 1280
re-lays the room out on the same editor. Settings mounts as an opaque layer
over the still-mounted room
instead of replacing it (`ui/shell.rs`). `AppState::open_settings` blurs the
source editor, and the covered source editor is read-only, so an edit or an
undo typed for the page cannot change the hidden document; a divider drag
already underway is snapped and ignored. The docked field (and with it the
WebView) unmounts under Settings, as it did when the whole room was replaced,
so its shortcuts and WebView never run behind the page. The conflict banner
stays mounted — its comparison and focus survive the page — with its
J/K/Escape bindings unbound while the page covers them.

**Covered input, one mechanism.** The covered workspace is `visibility:
hidden` as well as `disabled` and out of hit testing. nsh 0.8 keeps a hidden
subtree's frames (and a scroll view's offset), so the editor's model is
untouched, while the platform drops the focus held inside it, prunes it from
Tab traversal, its wheel latch and hit testing, and hides it from assistive
technologies on Win32, AppKit and GTK 4. Windows 11 x64 remains the
public-quality target; the Headless proofs run there.

Proof tests (Headless, `crates/mt-app/src/ui/shell.rs`):

- `settings_round_trip_keeps_the_editor_and_its_state` types on a plain line,
  places the caret and a selection, opens and closes Settings, and proves the
  same editor node still replaces exactly the selected character, that two
  `mod+z` presses take back the post-Settings edit and the edit typed before it
  (the old undo stack crossed), and that a scrolled viewport returns to the
  same row at the same y. A `q` typed for the page, a direct text injection
  into the covered editor and a `mod+z` while the page is open all leave the
  document unchanged.
- `crossing_the_breakpoints_keeps_the_editor_and_its_state` does the same
  across 1440 → 1200 (the 1280 boundary), 1200 → 1000 (the 1040 boundary) and
  1000 → 1300 (both at once): the editor node id never changes, the 1040
  crossing moves the editor's x (so a frozen layout memo fails the proof), the
  selection still replaces in place at 1200 and the selection placed before
  the 1040 crossing replaces after it, the undos take back each edit and the
  edits typed before the 1280 and 1040 crossings, and the scrolled viewport
  keeps its row and y across every crossing.
- `a_rebuilt_editor_loses_the_state_the_retention_proofs_watch` is the
  negative control: a generation-keyed row rebuilds the document, and the same
  probes read the selection, the scroll offset and the undo history as lost.
- `returning_from_settings_keeps_the_room_mounted_in_place` keeps the recovery
  banner and the document slot mounted with no layout animation across the
  Settings round trip.
- `a_language_switch_inside_settings_keeps_the_editor_and_its_state` presses
  the Settings language choice, waits for the page's heading and the title
  row's visible controls to read `设置`/`审查` (the English copy is gone), and
  reads the same editor node with its selection, scroll offset and undo
  history intact; the type over the selection replaces in place, and two
  undos take back the post-switch and the pre-switch edits.

**Not probed: the focus hand-off.** `close_settings` asks the retained editor
for the keyboard, but Headless does not deliver a plain key to the editor after
the covered page closes, so the proofs assert the document state and not where
the keyboard went. The live-desktop walk-through (Goal 24) covers it; the state
retention this lane owns is proven.

**Measured limit: tab switches.** `document::column` keys the editor row by the
active tab's id, so switching tabs unmounts the editor. nsh 0.8 keeps an
`Editor`'s model (selections, scroll offset, undo) in the mounted component and
the app holds no snapshot of it, so a tab switch loses the previous tab's caret,
scroll offset and undo history. The active tab's state survives opening and
closing Settings and crossing the breakpoints, as the tests above prove.
Observed in the same Headless fixture: switching tabs changed the editor's
node, the typed text stayed (the app owns it), and one `mod+z` left that text in
place — the undo history did not cross.

**Superseded by Goal 27 (2026-12-16):** the tab owns its own bounded edit
history (`mt_core::editing::EditHistory`, `state/undo.rs`), and
`Mod+Z`/`Shift+Mod+Z`/`Mod+Y` walk it while the source editor has the focus,
so a tab switch no longer loses undo or redo. The caret and scroll offset are
still the mounted editor's, which the Goal 27 proofs record as the remaining
per-switch cost; the undo limit above no longer holds.

**Language switch inside Settings: closed 2026-12-09.** The window root
(`shell_root`, `ui/shell.rs`) mounts once. The language is a memo over
`settings.language`; the copy-bearing surfaces (title row, Settings page,
overlay layer, banners, status lines and docked fields) are `copy_region`s
bound to it, and the rail re-keys on `(layout, language)`, so a switch replaces
those regions and leaves the room, the stage and the mounted editor as they
are. The proof above presses the Settings language choice and reads the
unchanged editor node with its selection, scroll offset and undo history, so
the second limit recorded by this lane no longer holds.

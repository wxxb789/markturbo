# Goal 24 — GUI E2E verification (deferred live-desktop checks)

## Objective

Execute the live-window checks [Goal 21](21-apple-grade-motion.md) owes but
could not run on 2026-12-08: lane 21-E's frame-cost gate (`before` and `after`)
and the conductor's desktop walk-through (Done when 7). Everything headless,
and the frame-time probe itself, already landed with Goal 21's lanes; this goal
only captures the numbers and the eyes-on evidence on a desktop that presents
frames. It re-implements nothing.

## Why this goal exists

On 2026-12-08 the RDP session's composition clock was throttled: 80 consecutive
`DwmFlush` waits measured a 93.09 ms median (~10.7 Hz). The Goal 21 probe ran
and saw every window (20/20 per scenario, `presented: true`), but the intervals
were the session's refresh, not the app's frame cost. Recording them would fail
the gate trivially and misstate the product. Missing data is never a pass: Goal
21's Done when 6 stays pending until this goal records real numbers.

## Entry condition: prove the desktop presents at its refresh rate

On the Windows 11 x64 desktop that will run the checks:

```sh
powershell -NoProfile -Command "Add-Type -TypeDefinition 'using System;using System.Diagnostics;using System.Runtime.InteropServices; public class D { [DllImport(\"dwmapi.dll\")] public static extern int DwmFlush(); public static void Run(){ var sw=Stopwatch.StartNew(); var t=new double[80]; for(int i=0;i<80;i++){ long a=sw.ElapsedTicks; D.DwmFlush(); t[i]=(sw.ElapsedTicks-a)*1000.0/Stopwatch.Frequency; } Array.Sort(t); Console.WriteLine(\"median {0:F2}ms p95 {1:F2}ms max {2:F2}ms\", t[40], t[76], t[79]); } }'; [D]::Run()"
```

Pass: median within a few milliseconds of one display refresh (≈16.7 ms at
60 Hz, ≈6.9 ms at 144 Hz). A median near 90–100 ms means the remote desktop is
throttling composition; stop and record BLOCKED with these numbers. `mt.py
probe frame` runs this same preflight itself and refuses to launch above 33 ms,
so the standalone command is for diagnosis. On RDP also set
`HKCU\Software\Microsoft\Terminal Server Client\RemoteDesktop_SuppressWhenMinimized`
to `2` and keep the client restored, as
[verification.md](../verification.md) requires for native acceptance.

## Checks

### 1. Goal 21 frame-cost gate: the `before` baseline

The head to measure is the commit that merged lane 21-E (PR #122) before any
motion lane, with lane 21-B (`c909b91`) already in its history: Goal 21
amendment 3's baseline point. If `main` has already integrated 21-A/21-C/21-D,
check out that merge commit, build it, and keep the revision named in the
record.

```sh
cargo build --release --locked -p mt-app --bin markturbo
uv run --locked --project .harness .harness/mt.py probe frame \
    --out target/frame-probe-before.json
```

`mt.py probe frame` opens `fixtures/perf/large-10k.md` (10,000 lines) in Split
on the release executable, records 20 triggers per scenario, prints one line per
scenario, and exits non-zero on a BLOCKED report or a scenario without all 20
windows. Keep the printed report and the executable's SHA-256.

### 2. Goal 21 frame-cost gate: the `after` numbers

After lanes 21-A, 21-C and 21-D merge, on the integrated head, with the same
machine, settings, probe and fixture:

```sh
cargo build --release --locked -p mt-app --bin markturbo
uv run --locked --project .harness .harness/mt.py probe frame \
    --out target/frame-probe-after.json
```

Pass, per scenario (never pooled): after `p95 ≤ before p95 + 1 ms`, and no
frame above 33 ms inside an after-build animation window. Amendment 5's instant
case is the one where a scenario is instant in the **baseline**: it has no
animation-window frames to compare, so capture toggle latency from input to the
first presented frame in which the sidebar visibly changes (real input plus the
probe's `first_frame_ms` as the floor) and compare after p95 ≤ before p95 +
1 ms. None of the current baseline scenarios is instant (the sidebar animates
over `RAIL_WIDEN_MS`). If a lane instead makes an animated baseline scenario
instant in the after build, the p95 comparison has no after frames; record the
same toggle-latency measurement and the reason rather than dropping the
scenario.

The probe's clock is the compositor-paced frame tick, not DXGI `Present`
completion; a paint or present that overruns a refresh delays the next tick, and
the runner refuses a session whose `DwmFlush` median exceeds 33 ms. If
PresentMon or a second instrument is available on the measurement machine,
record it alongside the first run to corroborate the tick intervals.

Record both tables in `docs/goal-21-acceptance.md`, each with its revision,
executable hash, date and host.

### 3. Goal 21 Done when 7: the desktop walk-through

On the release build, at **720×480** and **1920×1080**, in **light** and
**dark**, check every motion class. Open a document with several headings and a
long list first; keep the sidebar with a few tabs.

| Class | Trigger | What to see |
| --- | --- | --- |
| Banner appear/disappear | modify the open file on disk, then resolve | height and opacity grow from the top in 200 ms; the document below moves without a jump; 150 ms exit |
| Sidebar collapse/expand | `Ctrl+B` (or the strip's toggle) | wide: the stage pushes, the panel fades in 160 ms; narrow: the panel slides over; no label clipping |
| Card enter/exit | `Ctrl+W` on a dirty tab, then Cancel | scrim fades, card rises 4 px and scales 0.96→1 in 200 ms; 150 ms exit; no jump on reopen mid-exit |
| Menu | open and close the title menu | 125 ms in, 90 ms out, origin top-right; no jump under the pointer |
| Status notice | save, or start a WebView navigation | 4 px rise and fade in the reserved line; no viewport resize |
| Press/hover | hover and hold rows and buttons | 100 ms hover, instant press-down, 120 ms release; no text scaling |
| Filament | hold Send on the consent card | 900 ms linear charge; release cools from the reached value; 3 steps under reduced motion |
| Stale drain | edit after a Review result | field ink and column words drain together over 1200 ms |
| Heat | answer/J/K through findings | ignite 90 ms, cool 1260 ms to ember; cooling never jumps upward |
| Camera glide | open a Review and step findings | 360 ms glide only on arrival; `J`/`K` and hunk stepping stay instant |
| Surface switches | tabs, rooms, fields, theme | instant, 0 ms; panes cycle the divider slide (Amendment 6) |
| Numbers | findings count, revision pips, byte counts | instant glyph replacement, tabular figures |
| Recovery rows | restore or discard a checkpoint row | the remaining rows slide in 150 ms |
| Focus | tab through controls | focus ring and underline appear in 0 ms |
| Divider / pane cycle | cycle `Edit → Split → Preview` from the title row | the divider slides to its stop; the sidebar pushes wide and slides narrow (Amendment 6) |
| Drop screen | drag a file over the window | the drop screen slides in; reduced motion replaces the slide with opacity (Amendment 6) |
| Clean reload | resolve a conflict with **Use disk version** on a clean buffer | the document slips about 6 px; the reload never jumps (Amendment 6) |
| Reduced motion | Windows Settings → Accessibility → Visual effects → Animation effects **off**, repeat the spatial classes | opacity-only fallbacks ≤100 ms, banners/cards dismount without spatial motion, the camera jumps |

Record each class as PASS or FAIL with the size and appearance it was seen at;
a class seen only at one size is not a pass for both.

### 4. Goal 21 Done when 4: the 720×480 floor

At the minimum window size in both appearances, confirm no horizontal overflow
and no shifted slot: the WebView status line keeps its reserved height, the
Settings Base URL note keeps two lines, the CJK font disclosure keeps its
height while download/applying, and the Compare panel stays inside the field.
The headless assertions are in the Goal 21 lane records; this is the visual
confirmation.

### 5. The existing large-document probe (Done when 6's first half)

```sh
cargo test --profile release -p mt-core --test performance -- --nocapture
cargo test --profile release -p mt-core --test performance -- --ignored --nocapture
```

The first run parses the 10,000-line fixture inside its bound; the second is the
opt-in 100,000-line probe. Record the pass/fail and wall times.

### 6. Deferred ≥60 Hz motion & frame-cost checks from Goals 26–28

Functional live-desktop E2E for Goals 25–28 was verified on Windows 11 x64 on
2026-12-16 ([`docs/goal-29-live-desktop-e2e.md`](../goal-29-live-desktop-e2e.md)),
but the same ~32 Hz RDP / `SPI_GETCLIENTAREAANIMATION = False` session cannot
certify frame-rate- or animation-dependent criteria. Those remaining high-Hz
items are tracked here alongside Goal 21's desktop walk-through so they do not
lose an active home when Goals 26–28 are archived:

- **Goal 26 (bilingual pane):** live-desktop visual polish and synchronized
  scroll smoothness on Windows 11 x64 at ≥60 Hz with Animation effects ON
  ([archive/26](archive/26-side-by-side-bilingual-translation.md)).
- **Goal 27 (large-file manual editing):** live-desktop typing frame-cost
  measurement (`mt.py probe frame`) on Windows 11 x64 at ≥60 Hz
  ([archive/27](archive/27-direct-manual-editing-and-safe-save.md)).
- **Goal 28 (inline agent edit):** live-desktop spatial motion & visual polish
  (proposal heat ignite/cool, cold-struck diff presentation, consent filament
  charge) on Windows 11 x64 at ≥60 Hz with Animation effects ON
  ([archive/28](archive/28-inline-agent-assisted-editing.md)).

## Done when

1. The `DwmFlush` preflight passes, and its numbers are in the record.
2. `before` numbers exist for all five scenario windows (20/20 windows,
   `presented: true`), with the revision, executable hash, date and host.
3. `after` numbers exist for the integrated head and every scenario passes its
   own comparison; if a scenario is instant, its toggle latency is measured
   from real input.
4. The walk-through is recorded per class at 720×480 and 1920×1080, light and
   dark, with the reduced-motion pass.
5. `docs/goal-21-acceptance.md` carries the results and Goal 21's Done when 6
   and 7 are marked only when their evidence is complete. No number is ever
   estimated or copied from another machine.
6. The deferred ≥60 Hz motion & frame-cost checks from Goals 26–28 (section 6
   above) are recorded alongside Goal 21's walk-through in
   `docs/goal-29-live-desktop-e2e.md` (or `docs/goal-21-acceptance.md`).

## Failure control

- Recording a throttled or headless session's frame intervals as a measurement.
- Pooling scenarios, dropping a window's frames, or reporting a block as a pass.
- Claiming the walk-through from headless screenshots.

# Goal 21 implementation and acceptance record

Contract: [Apple-grade motion](goals/21-apple-grade-motion.md).

## Lane status

| Lane | Scope | State |
| --- | --- | --- |
| 21-B | Layout stability (WebView status, Compare, cards, sidebar) | merged in `c909b91` (PR #120) |
| 21-E | Frame-time probe and the `before` baseline | probe landed; baseline capture deferred to [Goal 24](goals/24-gui-e2e-verification.md) |
| 21-A | Emission (`glow.rs`, `motion.rs` Heat, rail dot, stale drain) | not started |
| 21-C | Pointer and keyboard motion (sidebar, prims, titlebar) | not started |
| 21-D | Editor retention | PR #123 |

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

- `before`: pending a presenting desktop; [Goal 24](goals/24-gui-e2e-verification.md)
  carries the preflight and the exact command.
- `after`: cannot be measured before lanes 21-A, 21-C and 21-D land; the
  integrated head does not exist yet.

Done when 6 stays pending until both number sets exist and each scenario passes
its own comparison: after `p95 ≤ before p95 + 1 ms`, and no frame above 33 ms
inside an after-build animation window.

## Detection coverage

Not a substitute for the numbers above: the probe's window bookkeeping (a
window closing on its first post-duration frame, a window with no frame
reporting `null`, scenarios never pooled, the nearest-rank percentile, the 20
triggers per scenario, the window = motion token) is unit-tested in
`crates/mt-app/src/frame_probe.rs`; the report summarizer that refuses a BLOCKED
or non-presenting run is `probe.frame_probe_summary` with tests in
`scripts/tests/test_probe.py`.

## Lane 21-D: editor retention (Done when 5)

The window is no longer re-keyed by the layout breakpoint. The window root
(`shell_root`, `ui/shell.rs`, called from `app.rs`) re-keys the shell when the
language changes, but a breakpoint is a value the mounted shell reads
(`Layout::of(shell::client_width_now())`); the rail is the only surface keyed
by it. Crossing 1040 or 1280 re-lays the room out on the same editor. Settings
mounts as an opaque layer over the still-mounted room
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
Keeping every open tab mounted would need one editor and native input per tab
and a hand-off of the single `attach_source_editor` owner, which this lane did
not take on; the limit is recorded here rather than claimed as preserved.

**Second limit: a language switch inside Settings.** The window root
(`shell_root`, `ui/shell.rs`) still re-keys the shell on a language change,
because the app's copy is read at build time; a language switch therefore
rebuilds the source editor, even from inside Settings. Opening and closing
Settings without a language change, and crossing the breakpoints, keep the
editor as the proofs above show. Making the copy reactive would remove the
re-key and is the next step if the owner wants this limit closed.

# TSX surfaces

`../App.tsx` is the shipped root: it places Rust regions from `app/native` and
TSX surfaces inside them. `titlebar/` is the reference to copy.

## Layout

- `app/<domain>/*.tsx`: one domain's UI; `bridge.ts` holds its awaited accessors.
- `app/ui/`: the shared kit. Extend it only for what a second domain needs.
- `src/bridge/<domain>.rs`: the module TSX imports as `<Domain>`.
- Delete `src/ui/<domain>*` once nothing else in Rust uses it.

A Rust region stays the slot and owns what is not drawing (key bindings, focus):
`<TitleBar><TitleRow /></TitleBar>`. The Rust root (`src/app.rs`, builds without
a bundle) has no TSX surfaces; keep only what its tests need.

- Keyboard focus matches the Rust base: a TSX surface claims no focus the Rust code only intended.
- Give slot content an explicit height, not `flex: 1`.

## Bridge

- `model(cx) -> Memo<<Domain>Model>` through `view_model(..)`: one small
  `JsObject` per surface. No document text and no secrets.
- `strings(cx) -> Memo<<Domain>Strings>`: built from `i18n::t` and the settings
  language. Copy lives in Rust only.
- Commands take `cx: &mut ModuleCx` and call `crate::host::state()`; the guard
  logic stays in Rust. A fieldless `PropEnum` serves a menu of commands.
- Every export with `cx` returns a Promise, or `Accessor<T>` behind one:
  `export const model = await Titlebar.model();`.

## Kit

- Colours are `theme.json` tokens used as classes (`bg-room`, `text-ink-rest`,
  `border-hairline`, `bg-ink-06`). `tokens.rs` is the source; a new colour goes
  there and into `theme.json`, which `mt.py check fast` compares.
- Sizes, fonts and motion: `ui` from `ui/tokens` (`Ui.tokens()`). Add a field to
  `src/bridge/ui.rs`; never copy a number. Spread `uiText` on a `Text`.
- `Pressable`: hover and press plate, colour timing, `role="button"`, no window
  drag. `Label`: a `Text` that follows its `Pressable`'s timing. `Action`: the
  quiet or `strong` text button.
- `If` and `Each` are globals; `Each` items are accessors.

## Test ids

- Keep every id, role and accessible name. Write `testID="literal"` at the call
  site, so the native selector guard finds it.
- UI Automation skips a `<View testID>` with no role, label or `onPress`, as it
  skips a plain Rust view.
- Extend `tests/tsx.rs` (`cargo test -p mt-app --test tsx`) with the domain's
  ids and presses; do not add one test per control.

## Check

`nsh check crates/mt-app/App.tsx` type-checks against the Rust exports.
Hot reload: see `docs/development.md`.

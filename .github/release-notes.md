# MarkTurbo __VERSION__

Channel: **__CHANNEL__**.

<!-- CI replaces this with the complete signing status. For an unsigned
build, it must explicitly warn that the installer is unsigned; it must never
describe an unsigned artifact as signed. -->
__SIGNING_STATE__

## What's new in __VERSION__

- **The interface moves, the editor stays.** Opening Settings or crossing a
  layout breakpoint re-lays out the surrounding room without remounting the
  source editor, so caret, selection, scroll offset, and undo history survive.
  Switching the interface language rebuilds only the copy, not the document.
- **Motion that explains itself.** Hover ink, the sidebar collapse and expand,
  command palette stepping, and revision hunk reveals share one easing
  vocabulary. A reduced-motion preference turns them into instant changes
  without hiding the state they showed.
- **Large vaults stay responsive.** The sidebar tree and the command palette
  are virtualized: a thousand entries mount tens of rows, and the palette's
  keyboard highlight scrolls its row into view.
- **Markdown opens in MarkTurbo.** The installer claims `.md`, `.markdown`,
  `.mdown`, and `.mkd`, runs a single instance, and a later launch or a
  system-opened file opens in the running window and brings it forward.
- **Platform upgrade.** Every nsh crate is now 0.12.0, including the platform
  fixes that release carries.
- **Deeper modules.** The review, revision, settings, editor, and provider
  slices were consolidated behind narrower interfaces. No behavior change is
  intended; report anything that differs.

## Download

Platform status: __PLATFORM_STATE__

Download [__ARTIFACT__](https://github.com/wxxb789/markturbo/releases/download/v__VERSION__/__ARTIFACT__),
the [checksum sidecar](https://github.com/wxxb789/markturbo/releases/download/v__VERSION__/__ARTIFACT__.sha256),
and [release.json](https://github.com/wxxb789/markturbo/releases/download/v__VERSION__/release.json)
from this release. The single Windows installer follows the name
`MarkTurbo-Setup-<version>.exe`; `release.json` records its version, channel,
signing state, and payload inventory.

SHA-256 (`__ARTIFACT__`): `__CHECKSUM__`

In PowerShell, compare the displayed hash with the checksum above and the
sidecar before running the installer:

```powershell
Get-FileHash -Algorithm SHA256 '.\__ARTIFACT__'
Get-Content '.\__ARTIFACT__.sha256'
```

Or verify the `sha256sum`-format sidecar from the download directory:

```sh
sha256sum --check '__ARTIFACT__.sha256'
```

Do not install if the hashes differ. Read the signing status above: an unsigned
installer carries no publisher identity, and a self-signed test build is not
trusted by Windows by default.

## Install

Run the verified installer. Installation is per user, without administrator
rights, under `%LOCALAPPDATA%\Programs\MarkTurbo`. Launch **MarkTurbo** from the
Start menu. The installer also registers Shell App Paths and an uninstaller.
Uninstall removes application-owned installation files; user Markdown,
settings, and recovery data live elsewhere and survive uninstall. A running
instance is closed before application-owned files are removed. Running this
installer over an earlier installed version replaces the application files in
the same per-user location; user documents, settings, and recovery data live
outside the installation directory and are untouched. Compatibility with an
older portable distribution is not claimed.

## First Review

1. Choose **Open Folder** for your workspace or **Open Bundled Sample** on the
   welcome screen. Open an artifact, or use **New** or **Paste** for a rough
   prompt or plan.
2. In **Settings**, configure the provider wire format, model, base URL, and
   credential using secure storage or session-only use. Never put the key in
   your document, screenshots, or settings file.
3. Inspect **Context** and explicitly select any named Effective Agent Context
   sources to include. Only `codex-agents-md-2026-08-29` is a verified profile;
   other harness discoveries are inventory-only.
4. Start **Review**, choose the lens and scope, and inspect the endpoint and
   listed content before choosing **Send to model**. Read the findings and
   clarification questions. Review does not apply changes automatically.
5. Answer the relevant questions and choose **Prepare revision**. Confirm its
   separate disclosure before **Send revision**, inspect and approve or reject
   each proposed change, then choose **Apply approved** and save the result you
   want to keep.

See the [first-Review walkthrough](https://github.com/wxxb789/markturbo/blob/v__VERSION__/README.md#first-review)
and [privacy explanation](https://github.com/wxxb789/markturbo/blob/v__VERSION__/README.md#privacy)
for local operations, endpoint disclosure, credentials, recovery, and logs.

## Local data

Local usage counts are optional and **off by default**. When enabled in
**Settings**, MarkTurbo keeps coarse daily counts (first launch, document opens
and pastes, Review starts and completions with a coarse duration, submitted
clarifications, revision decisions, applied revisions, saves, provider and
credential failures, blocked stale applies, recovery restores) in `usage.json`
under the runtime data root for up to 180 days. The counts contain no document,
selection, answer or model text, no credentials, paths, file names or precise
times, and they are never uploaded. Settings shows the summary and per-day
counts and provides enable/disable, a deliberate JSON export, and Clear; see the
[privacy explanation](https://github.com/wxxb789/markturbo/blob/v__VERSION__/README.md#privacy).

## Screenshots

Goal 09 release-build visual matrix contact sheets:

- [Default viewport](https://github.com/wxxb789/markturbo/blob/v__VERSION__/docs/evidence/goal-09/final5/contact-default.png)
- [Minimum viewport](https://github.com/wxxb789/markturbo/blob/v__VERSION__/docs/evidence/goal-09/final5/contact-minimum.png)
- [Wide viewport](https://github.com/wxxb789/markturbo/blob/v__VERSION__/docs/evidence/goal-09/final5/contact-wide.png)

These are screenshots, not a Review demonstration recording. That recording is
pending.

## Known limitations and acceptance

- Windows 11 x64 is the only public-quality target. Windows 10 x64, macOS, and
  Linux remain compatibility-only, not public-quality platforms.
- Release checks: __ACCEPTANCE_STATE__
- Semantic Review and Translation require a configured model endpoint; local
  editing and inspection remain available without one. Hosted endpoints receive
  only the source content disclosed and confirmed for the operation, plus
  protocol framing.
- PlantUML rendering requires a local PlantUML/Java installation. Mermaid, D2,
  math fonts, and the sample are embedded in release builds.

The [Product Contract](https://github.com/wxxb789/markturbo/blob/v__VERSION__/PRODUCT.md)
defines the product scope; the archived
[release contract](https://github.com/wxxb789/markturbo/blob/v__VERSION__/docs/goals/archive/10-ship-primary-platform-release.md)
retains the acceptance gates as execution deferred, not accepted. A pending
acceptance status is not a claim that this release passed them; publishing an
installer does not assert that they passed.

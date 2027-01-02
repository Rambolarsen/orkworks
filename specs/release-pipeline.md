# Release Pipeline — Daily Builds and User-Controlled Updates

## Approved scope extension — 2026-09-10

This section defines the next release increment and supersedes conflicting
alpha-only requirements below. The source wiring for signing and native
artifact verification of the existing tag-driven release path is implemented.
The daily-build source wiring is implemented as of 2026-09-15; its required
credential-backed manual run has not yet been recorded. Packaged Apple Silicon
macOS and Windows builds now implement update discovery and download, while
native in-app installation remains deliberately unavailable. Credential-backed
trust, native certificate validation, and installed-app validation remain
external delivery prerequisites.

### Source-wiring status — 2026-09-14

`.github/workflows/release.yml` now uses the protected `release` environment
for the macOS and Windows build jobs. `apps/desktop/electron-builder.yml`
requests macOS DMG/ZIP signing and notarization, nested sidecar signing, and
Windows NSIS Authenticode signing with updater signature verification. The
DMG remains a manual installer with update-info generation disabled; the ZIP
is the sole macOS payload represented in `latest-mac.yml`. The macOS job
decodes the base64 App Store Connect Team Key to a mode-600 `.p8`
under `RUNNER_TEMP`, passes its path to electron-builder, and removes it after
packaging. The Windows job currently supports base64 `.pfx`/`.p12` secrets;
managed signing is not wired and requires separate workflow integration. The
workflow runs a pre-checksum packaged-artifact gate, macOS and Windows native
checks, and the Windows installer smoke test; it then generates
`SHA256SUMS.txt` and reruns the full verifier before upload. It publishes a
draft only after both platform jobs pass.

The exact credential contract and operator steps are in the [signed release
runbook](../docs/agents/release-signing.md). Source tests can prove this
wiring, but cannot prove a trusted certificate chain, Apple notarization,
stapling, or a credential-backed native release. Issue #511 owns installed
older-build update testing.

### Daily source-wiring status — 2026-09-15

The unified release workflow now freezes one event SHA, calls Main CI at that
same commit, stages CI-only desktop/Rust and native nightly versions, builds the
existing signed macOS arm64 and Windows x64 targets, and publishes only after a
real draft's exact assets, GitHub digests, checksum manifest, updater metadata,
source marker, and immutable tag target cross-check. Stable metadata remains on
`latest`; nightlies use the explicit custom `nightly` channel. Scheduled and
manual runs are serialized, exhaustively recheck paginated release state before
work and publication, and skip only a complete published nightly for the same
source SHA. ADR 0059 records the environment and CI-token trust boundary.

Source and mixed-feed tests cover this wiring. Delivery of issue #510 still
requires the repository owner to configure the protected `release` environment
and a repository-scoped GitHub App to mint separate installation tokens for
nightly preparation and publication, then record one successful signed manual
nightly and an unchanged-SHA no-op run using the steps in the
[signed release runbook](../docs/agents/release-signing.md).

### Purpose and distribution channels

Everyday OrkWorks sessions should run an installed application whose frontend
and bundled sidecar are independent of agent edits, branch switches, and builds
in a development checkout. This removes a source of interference; it does not
establish the cause of the reported blank windows or claim to fix all such bugs.

Keep the existing manually tagged stable release path. Add a nightly channel
for Apple Silicon macOS and Windows x64, using GitHub Releases as the artifact
and update-metadata host. Linux and Intel macOS remain local-only packaging
targets. A stable installation checks stable releases; a nightly installation
checks nightlies. Channel switching and automatic downgrades are out of scope.
The first migration from an unsigned development/alpha build is a manual install.

### Daily workflow and version identity

- Schedule a nightly run at 03:23 UTC, with manual dispatch for the same flow.
  GitHub schedule timing is best effort, not a delivery-time guarantee.
- Resolve one immutable `main` commit at the start and use it for every check,
  platform build, and release record. Manual dispatch must also resolve `main`,
  never publish arbitrary branch content; a non-`main` dispatch must fail
  visibly before checkout or dependency installation.
- Skip Main CI and packaging when that commit already has a successfully
  published nightly. A failed attempt must remain retryable; publication, not
  tag existence, defines success. A publication-job rerun resumes its sole
  matching retained draft and uploads only missing assets after verifying the
  existing asset bytes by size and GitHub SHA-256 digest.
- Require the complete desktop and Rust validation used by main CI for that
  exact commit, plus artifact verification and Windows installer smoke testing.
  A green check for another commit or a docs-only no-op is insufficient.
- Serialize nightly publication and recheck the last published source commit
  before publishing, so concurrent schedule/dispatch runs cannot race. After
  verifying its prepared tag still targets that source, exclude only that tag
  from the publication-time ordering comparison so it cannot block itself.
- Retain `package.json` as the stable base version. During CI only, derive a
  SemVer nightly such as `0.1.0-nightly.20260910.123456789.1` from that base,
  UTC date, GitHub run ID, and run attempt. Stage matching desktop and Rust
  versions without committing version bumps back to `main`. Validate native
  platform version fields as well as updater ordering; use separate numeric
  platform build identifiers where the packager requires them.
- Publish a unique, immutable tag and prerelease for each successful nightly,
  with source SHA and build identity in its notes. Do not overwrite old assets,
  move a rolling tag, mark a nightly as the stable latest release, or silently
  prune previously published releases in this increment.
- Stage both platforms and all channel-specific update metadata in a draft;
  publish only after all required checks and assets succeed. A failed platform
  must leave the preceding published update usable. Configure GitHub prerelease
  discovery explicitly and test it against stable and nightly releases together.

### Signing and update artifacts

Use `electron-updater` with the existing `electron-builder` packaging and a
fixed GitHub provider for `Rambolarsen/orkworks`. No separate update server is
needed. Keep provider configuration and network/download operations in Electron
main; the renderer cannot supply a feed URL, executable path, or release token.

macOS builds require a Developer ID signature, notarization, and stapling of
the app bundle before it is packaged. Sign the bundled Rust executable and any
other nested executable code. The DMG container is not treated as separately
stapled; verification mounts it and validates the contained app. Publish both
DMG (manual install) and ZIP
(updater payload), with the generated channel metadata and checksums. Windows
NSIS releases require Authenticode signing and verification against the expected
publisher. Keep checksum and publisher/signature verification enabled.

The owner provisions Apple Developer credentials and Windows signing credentials
through protected GitHub Actions secrets/environments. The implementation must
document exact secret names and setup without exposing values. Signing secrets
are available only to trusted release jobs, never pull-request builds. Missing,
expired, or invalid credentials fail the release before publication; no unsigned
fallback is permitted for either update channel. The [approved one-off
alpha](#approved-exception-one-off-unsigned-alpha-2026-12-23) sits outside both
channels and does not relax this rule. Do not embed a GitHub token in
the app. This design uses public release downloads; private distribution would
require a separate authentication design.

### In-app behavior and lifecycle

Add an Updates section in Settings showing installed version, channel, check
status, available version, release notes, and download progress. Provide a
native menu `Check for updates` entry reaching the same flow. Packaged builds
may check once after startup without interrupting work; explicit checks remain
available. Development builds and unsupported platforms show updates as
unavailable and never install.

The current flow is `Check for updates` then `Download`, followed by manual
installation from the signed release. Checking does not download; downloading
does not restart or stop sessions. Disable automatic download and installation
on ordinary quit. A downloaded update remains available for manual
installation; duplicate clicks coalesce into one operation, and stale events
cannot overwrite a newer check/download state.

Native in-app installation is deferred until signed installed-artifact
validation and a safe platform installer flow are available. The updater fails
closed before verification, session queries, confirmation, shutdown, or native
installer invocation. Issue #511 owns that future native-install validation.

Use a small main-owned updater service and narrow preload commands/events for
check, download, installation request, and read-only status. Preserve the
`electron/` versus `src/` boundary with independently defined IPC contract types.
Offline checks, GitHub rate limits, no eligible releases, interrupted downloads,
invalid metadata, signature/checksum failures, and install failures produce
readable status and a retry path while the existing app remains usable. Never
silently downgrade or replace user settings/metadata. Diagnostics must omit
credentials and session content.

### Processing review deadlines

Check the [processing register](gdpr-readiness.md#processing-review-deadlines)
from the exact release source at preflight and again before the stable draft,
nightly publication or unsigned alpha draft. A failed check stops that run.
Keep prior releases intact. After a reassessment, build from the reviewed
commit using the channel's existing version and approval rules.

Before manually publishing any draft, the owner must repeat
`python3 -B scripts/privacy_review.py --quarterly` from its exact source
and hold it if the check fails. This manual step remains outside Actions.
Passing the deadline check grants no release approval.

### Delivery and verification

Deliver this increment as separate tracked units:

1. [Signing and notarization (#509)](https://github.com/Rambolarsen/orkworks/issues/509)
   for the existing release artifacts, plus ZIP and
   updater metadata preparation. Verify signed macOS and Windows artifacts in CI.
2. [Daily workflow (#510)](https://github.com/Rambolarsen/orkworks/issues/510),
   CI-only versions, channel publication, and unchanged-commit
   skipping. Depends on signing; exercise success, partial failure, rerun,
   concurrency, and stable/nightly isolation with fixtures and a manual run.
3. [Main-owned updater and Settings/menu flow (#511)](https://github.com/Rambolarsen/orkworks/issues/511).
   Depends on usable signed channel
   artifacts. Test event ordering, disabled development mode, retry/error paths,
   confirmation/cancellation, unavailable session state, and shutdown sequencing.
   Verify an installed older signed build can download and install a newer one
   on macOS and Windows, preserving settings and requiring explicit restart.

Each unit updates operator/user documentation and records its actual validation.
No release is declared update-ready based solely on source tests or successful
packaging. Credentials and installed-app platform verification are external
delivery prerequisites, not assumed available.

### References

- [electron-builder auto-update requirements](https://www.electron.build/v26/docs/features/auto-update/)
- [Electron code signing](https://www.electronjs.org/docs/latest/tutorial/code-signing)

## Approved scope extension — Private Microsoft Store beta, 2026-12-01

The pilot gives invited Windows 11 testers a Store install and update path
without importing a test certificate. The signed GitHub stable and nightly
channels follow the approved requirements above. Track the scope decision in
[#2605](https://github.com/Rambolarsen/orkworks/issues/2605).

### Package, audience, and update ownership

- Publish one Windows x64 AppX/MSIX build from a recorded `main` commit to a
  **Private audience**. Set acquisition to free and leave public scheduling
  disabled. The owner maintains one Partner Center known-user group. Testers use
  their invited personal Microsoft accounts, and tester addresses stay in
  Partner Center. [Microsoft visibility options](https://learn.microsoft.com/windows/apps/publish/publish-your-app/msix/visibility-options#private-audience)
- Use the exact Package Name, Publisher, and Publisher Display Name assigned
  in Partner Center. The test AppX and Store identity are distinct, so testers
  start from a fresh Store install. Use strictly increasing four-part versions
  within the Store identity, with the fourth part initially zero. Record the
  source commit, package version and SHA-256 for each submitted artifact.
  [Package requirements](https://learn.microsoft.com/windows/apps/publish/publish-your-app/app-package-requirements?pivots=store-installer-msix)
- Bundle the Electron app, sidecar and native resources. Reuse the
  [qualified x64 AppX build](https://github.com/Rambolarsen/orkworks/pull/2559)
  with the C runtime linked into the sidecar. Declare `runFullTrust` for the
  desktop executable, bundled sidecar and user-selected shell workflows. Explain
  the capability and ordinary workspace flow to the certification reviewer.
- Use Store certification and signing, followed by manual owner-controlled
  publication. Build a reviewable artifact with no publisher credentials in
  GitHub CI. The owner reviews the listing, privacy-policy URL, declarations,
  age rating, audience and publication settings in Partner Center before each
  submission. [Store readiness checklist](https://learn.microsoft.com/windows/apps/publish/store-readiness-checklist)
- Give the Store sole ownership of app updates for this build. The Electron
  main process identifies the Store build using packaged metadata and skips the
  GitHub updater. Settings and the native menu identify the Store as the update
  source. The Store controls update timing, including any user or device
  policy for automatic updates.
- Use a dedicated app profile for Store settings and qualification on a
  disposable workspace. Keep existing sessions and configuration usable in
  their original installation. The pilot starts with testers closing OrkWorks
  after ending their sessions before applying an update. Record how a pending
  Store update behaves while a workspace and shell session are active before
  broadening participation. Recovery uses a corrected, higher-version
  submission through the same private audience. Retain the previous source and
  artifacts for diagnosis and rebuilding.

### Delivery and acceptance

1. The owner verifies an Individual Microsoft developer account, reserves
   OrkWorks, and supplies the Product identity fields. Confirm the approved
   audience, a privacy policy for the actual build, and certification notes.
   Record the distribution and updater ownership decision before implementation.
2. Add the Store packaging profile and verify the manifest, app dependencies,
   hashes, identity and version. On clean Windows 11 x64, use a test certificate
   for the local preflight and record Windows App Certification Kit results.
   Verify launch, workspace open, ordinary shell startup and session cleanup.
   Run the existing AppX and GitHub release/update checks for the touched paths.
3. The owner reviews and submits the first private package. From a clean test
   machine, verify that an invited account can install from the Store without a
   test certificate, and that an uninvited account cannot acquire the same
   listing through its link. Verify that the Store build makes no GitHub
   updater requests.
4. Submit one higher package version to the same audience. Verify the Store
   upgrades the installed package and the app remembers the workspace and
   recovers an ended session. Record what happens with an active shell during a
   pending update. The pilot is complete when both installed versions and the
   audience boundary have been verified. A public listing or nightly Store
   publication is a separate approval.

### Plan review

The existing AppX tests establish runtime behavior after sideloading. Store
certification, acquisition and update timing need evidence
from Partner Center and a real Store install. Dependencies are moderate given
the owner and Microsoft certification. Blast radius is low with a private
audience and dedicated identity. State changes are additive with a separate
profile and disposable workspace. Reversibility depends on stopping acquisition
and rolling forward with a higher version. Handling of active shells during
Store updates remains unverified and is part of the pilot.

## Approved exception: one-off unsigned alpha (2026-12-23)

**Status: approved by the owner on 2026-12-23.** Approval covers building one
unsigned alpha, `v0.3.0-alpha.1`. Publishing it is a separate owner decision
after the checks below pass. [ADR 0159](../docs/adr/0159-unsigned-alpha.md)
records the decision and [#3914](https://github.com/Rambolarsen/orkworks/issues/3914)
tracks the work. The workflow is implemented; it has not yet built a draft.

### Problem

People outside the project cannot try current OrkWorks. The latest published
installer is v0.2.0 from 2026-09-11, and `main` was 2,201 commits ahead of it on
2026-12-23. The `v0.3.0` release run failed on 2026-11-26 because
[the signing credentials were missing](https://github.com/Rambolarsen/orkworks/actions/runs/45760320028),
and no nightly has been published. Signing remains the goal. This exception
gets one current build to a small group of testers while the owner sets it up.

### Decision

- Publish at most one unsigned release, as a GitHub **prerelease** named
  `v0.3.0-alpha.1`, for Apple Silicon macOS and Windows x64.
- Leave the signed stable and nightly paths, their gates and
  [ADR 0058](../docs/adr/0058-signed-release-artifacts-and-native-verification.md)
  in force. A failed signed release never falls back to this path.
- End the exception when the alpha is published or when a signed release is
  published, whichever comes first. Another unsigned build, including a fix for
  this one, needs new owner approval. A failed or rejected draft does not use up
  the exception.

### Version and source

- Leave the existing `v0.3.0` tag where it is. It points at `a3891928` from
  2026-11-25, more than 1,200 commits behind `main`, and has no published
  release. The next stable release uses 0.3.1 or later.
- Build from one recorded `main` commit. Stage `0.3.0-alpha.1` in the desktop
  and Rust package files during CI only, as nightlies do. This replaces the
  historical "no pre-release suffixes" rule below for this build.
- The suffix keeps the build out of the update channels. The current updater
  accepts only stable and nightly versions, so an alpha shows updates as
  unavailable. The site's download links ignore prereleases and keep offering
  v0.2.0.

### Build and publication

- Use the separate [unsigned alpha workflow](../.github/workflows/unsigned-alpha.yml),
  which is dispatched manually and runs only from `main`. It does not use the
  `release` environment and receives no signing secrets.
- Keep `forceCodeSigning`, notarization and publisher checks unchanged in the
  default packaging configuration. Put the alpha's settings in a separate
  configuration that only the alpha workflow selects.
- On macOS, apply an ad-hoc signature to the app and sidecar. It lets macOS check
  the bundle for damage. It does not identify the publisher.
- Run Main CI on the exact source commit, then the existing package-content
  checks, Windows installer smoke test and packaged privacy recovery check.
  For the alpha only, replace the checks that require update files or a trusted
  signature, including the one in the Windows smoke test. Confirm the ad-hoc
  macOS signature and record the Windows files as unsigned. Keep every other
  check.
- Upload only the DMG, the Windows installer and `SHA256SUMS.txt` to a draft
  prerelease. Leave out the updater ZIP, blockmaps and `latest` or `nightly`
  metadata. Only the job that creates the draft gets `contents: write`.
- Publishing the draft creates the tag, which matches the signed workflow's
  `v*` trigger. Exclude `v*-alpha.*` from that trigger before publication.
- Keep the `sqlite-activation` feature off. Among releases, only signed macOS arm64 ones have it.

### Checks before publication

Record the source commit, workflow run, file hashes, OS versions and result of
each check in the implementation issue.

| Check | Required result |
| --- | --- |
| Download the DMG in a browser on a clean macOS account and install it | macOS blocks the first launch. **System Settings → Privacy & Security → Open Anyway** opens the app. It is not reported as damaged. |
| Download and run the installer on clean Windows 11 x64 | Any SmartScreen warning can be passed with **More info → Run anyway**. The app installs, starts and uninstalls. |
| Open an empty test workspace on each platform and run one shell session | The app starts its bundled sidecar, and the session runs and ends. |
| Install over v0.2.0 with disposable data on each platform | Existing sessions and settings still open. Record whether v0.2.0 can read the data afterwards. |
| Open **Settings → Updates** | Updates are unavailable. |

If one platform fails, do not publish that platform's file. Publish the other
only if the owner agrees and the release notes name the missing platform. Do not
ask testers to disable Gatekeeper, SmartScreen or antivirus software, or to
remove the quarantine attribute.

### Release notes

The notes must say:

- the build is unsigned, so the operating system cannot confirm who published it;
- `SHA256SUMS.txt` detects a corrupted download, but someone able to replace the
  installer on the release page could replace the checksums too;
- the tested first-launch steps for each platform, and that testers on managed
  computers may be unable to install it;
- testers should back up `~/.orkworks` and their app settings before replacing
  v0.2.0, with the recorded result of going back;
- the app will not offer updates, so testers must check the releases page and
  install the first signed build manually;
- what OrkWorks stores and sends, including the signed-knowledge refresh, checked
  against this build. Do not claim GDPR readiness, which
  [#2171](https://github.com/Rambolarsen/orkworks/issues/2171) tracks;
- the [rollup upgrade note](https://github.com/Rambolarsen/orkworks/issues/717),
  where to report problems, and the source commit.

### Risks and withdrawal

- **Impersonation.** Someone could offer a modified copy that looks equally
  unsigned. Link testers directly to the GitHub release and nowhere else.
- **No update path.** A serious bug cannot be fixed through the app. Keep the
  test group small enough to contact directly.
- **Withdrawal.** For a security or data-loss bug, delete the installer files,
  keep the tag and release page, state the reason at the top of the notes, and
  tell the testers. Installed copies cannot be recalled.

### Delivery

1. Done: the owner approved this section, and the ADR and issue exist.
2. Done: the workflow, packaging configuration, tag exclusion and tests that show
   the signed paths still reject unsigned builds.
3. Build the draft and run the checks.
4. The owner reviews the evidence and notes, then decides whether to publish.

## Existing alpha baseline (historical scope)

Electron + Rust sidecar cross-platform release pipeline for internal/alpha testing.

## Motivation

OrkWorks needs installable artifacts for early testers on macOS and Windows. There is currently no packaging tooling, no CI/CD, and no release process. This spec adds the minimum infrastructure to build, package, and publish alpha releases via GitHub Releases.

## Scope & Non-Goals

### In scope

- GitHub Release artifacts for macOS (DMG) and Windows (NSIS)
- GitHub Actions workflow triggered by git tag push
- Rust sidecar bundled as `extraResources` for all platforms
- Version source of truth: `apps/desktop/package.json` `version` field
- `cutting-release` repo skill for agent guidance
- Manual version bump, manual tag push
- Windows x64 NSIS install/uninstall smoke validation on the `windows-latest`
  release runner after packaging.

### Non-goals

- Code signing or notarization (alpha artifacts are unsigned; users bypass platform warnings)
- Application-binary auto-update (no update server, no `electron-updater`).
  Independently updated reference knowledge and its packaged fallback are
  governed by [Taskmaster knowledge](taskmaster-knowledge.md).
- Automated version bumping or changelog generation
- Broad Windows-version, architecture, or locale compatibility testing.
- GUI automation or first-launch runtime testing.
- Production distribution, store publishing, or installer branding

## Architecture

```
git tag vX.Y.Z ──> GitHub Actions (release.yml) ──> 3 parallel matrix jobs
                                                         │
                  ┌───────────────────────┬──────────────┬──────────────────────┐
                  ▼                       ▼              ▼
             macos-latest           windows-latest  publish job
             (mac arm64)               (win x64)      (draft)
                  │                       │
      pnpm install && build    pnpm install && build
                  │                       │
         pnpm package:release   pnpm package:release
                  │                       │
                  ▼                       ▼
       OrkWorks-*-mac-arm64.dmg OrkWorks-*-win-x64.exe
```

## File Changes

### New: `apps/desktop/electron-builder.yml`

```yaml
appId: ai.orkworks.desktop
productName: OrkWorks
directories:
  output: release
  buildResources: build
files:
  - dist/**/*
  - dist-electron/**/*
  - package.json
mac:
  category: public.app-category.developer-tools
  target:
    - dmg
  artifactName: OrkWorks-${version}-mac-${arch}.${ext}
  extraResources:
    - from: ../../crates/orkworksd/target/release/orkworksd
      to: orkworksd
win:
  target:
    - nsis
  artifactName: OrkWorks-${version}-win-${arch}.${ext}
  extraResources:
    - from: ../../crates/orkworksd/target/release/orkworksd.exe
      to: orkworksd.exe
linux:
  category: Development
  target:
    - AppImage
    - deb
  artifactName: OrkWorks-${version}-linux-${arch}.${ext}
  extraResources:
    - from: ../../crates/orkworksd/target/release/orkworksd
      to: orkworksd
nsis:
  oneClick: false
  allowToChangeInstallationDirectory: true
```

Linux and Intel macOS packaging configuration remains available for local development, but the tag-driven GitHub Release workflow publishes only Apple Silicon macOS and Windows artifacts.

### New: `.github/workflows/release.yml`

Triggered on canonical stable tag pushes matching `v*`; immutable `v*-nightly.*`
tags are excluded because the nightly run that created them already owns their
publication. The same workflow handles scheduled and manually dispatched
nightlies from `main`:

1. An unprivileged `preflight` job freezes and validates the source before any
   signing credential is exposed.
2. `prepare_nightly` checks remote release state, creates the immutable tag only
   when needed, and ends an unchanged-source run as a successful no-op.
3. `validate` calls reusable Main CI for canonical stable tags and new nightly
   candidates, always at the frozen source SHA.
4. A macOS arm64/Windows x64 matrix installs Node 26, Rust, pnpm, and frozen
   dependencies, then runs `pnpm package:release`, which:
   - maps the host platform/arch to the matching Rust target triple
   - builds the sidecar for that exact target
   - stages the built binary into `crates/orkworksd/target/release/`
   - runs `electron-builder` with the matching CLI arch flag
5. Each matrix job verifies `process.arch` and runs `pnpm verify:release`, which
   fails unless the installer, unpacked app,
   Rust sidecar, and each packaged hook-script file all exist.
6. The Windows runner runs `pnpm smoke:windows-installer`, which silently
    installs the generated NSIS artifact into a unique temporary directory,
    verifies the installed executable, Rust sidecar, and hook scripts, then
    uninstalls it and requires the directory to disappear within a bounded
    timeout. Before launching NSIS, the smoke test refuses to run if an
    OrkWorks uninstall entry is registered in either the per-user or
    per-machine Windows uninstall registry data. If post-install verification
    fails, it does not invoke the uninstaller, leaving the installation
    directory available for diagnosis.
7. Matrix jobs upload only verified release artifacts. `publish_stable` creates
   the stable draft with job-scoped `contents: write`; `publish_nightly` uses
   the protected CI token to assemble, validate, and publish the exact immutable
   prerelease asset set.

### Modified: `apps/desktop/package.json`

Additions to `scripts`:
```json
"build:rust:release": "cargo build --release --manifest-path ../../crates/orkworksd/Cargo.toml",
"package:release": "node scripts/package-release.mjs",
"verify:release": "node scripts/verifyReleaseArtifact.mjs",
"dist": "tsc -p tsconfig.node.json && vite build && node scripts/package-release.mjs"
```

Addition to `devDependencies`:
```json
"electron-builder": "^26.1.1"
```

### New: `skills/cutting-release/SKILL.md`

Repo skill that guides agents through the release process:
- Pre-release checks (clean working tree, tests pass)
- Version bump in `apps/desktop/package.json` (and optionally `crates/orkworksd/Cargo.toml`)
- Commit and push
- Tag creation: `git tag vX.Y.Z && git push origin vX.Y.Z`
- CI monitoring (watch the Actions run)
- Verify the draft release and artifacts
- Publish the release

## Sidecar Bundling

The sidecar path resolution exists in `electron/main.ts:147-152` and **must be updated** to handle the Windows `.exe` extension:

```ts
function getSidecarPath(): string {
  if (app.isPackaged) {
    const binaryName = process.platform === "win32" ? "orkworksd.exe" : "orkworksd";
    return path.join(process.resourcesPath, binaryName);
  }
  return getDevSidecarPath(__dirname);
}
```

electron-builder's per-platform `extraResources` blocks (see config above) copy the right binary name into the app's `resources/` directory, matching `process.resourcesPath`. The packaging script builds and stages the sidecar for the current host arch before invoking electron-builder, so each CI job produces an app bundle whose sidecar matches the bundled Electron arch.

## Artifact Verification

`apps/desktop/scripts/verifyReleaseArtifact.mjs` validates the generated
installer and unpacked app before CI uploads anything. It checks the expected
platform-specific sidecar name and the `resources/scripts/` directory used by
installed harness integrations, including each expected reporter script. This
catches incomplete packages while the build job still has the unpacked
application available for inspection.

## Version Management

- **Single source of truth:** `apps/desktop/package.json` `version` field (electron-builder reads it)
- `crates/orkworksd/Cargo.toml` version is bumped in lockstep — the `cutting-release` skill performs both edits in a single commit; the CI tag/version guard (see workflow step 2) fails the build if the tag doesn't match `apps/desktop/package.json`
- Both files currently sit at `0.1.0`, so the first release tag is `v0.1.0`
- **Tag convention:** `vX.Y.Z` (e.g., `v0.1.0`)
- **Cadence:** manual, ad-hoc for alpha
- **No pre-release suffixes** for alpha (no `-alpha.1`, `-beta`, etc.) — `0.x.y` itself communicates pre-1.0 status

## Edge Cases & Known Limitations

| Condition | Behavior |
|-----------|----------|
| macOS unsigned DMG | Gatekeeper blocks first launch; user right-clicks → Open to bypass |
| Windows unsigned NSIS | SmartScreen shows warning; user clicks "More info" → "Run anyway" |
| Local mac packaging | `pnpm package:release` builds the host arch only. The tagged release currently publishes Apple Silicon macOS output from `macos-latest`; Intel macOS packaging remains a local-only path until a reliable Intel runner is selected |
| Sidecar binary missing | `electron-builder` fails with a clear error if `cargo build --release` hasn't run |
| CI runner missing Rust | `dtolnay/rust-toolchain` action installs it; no manual setup needed |
| Tag push without version bump | CI guard (workflow step 2) compares `$GITHUB_REF_NAME` to `apps/desktop/package.json` and fails the job, so a stale tag never produces artifacts |
| Parallel tag pushes | Each tag triggers a new workflow run; they don't conflict |
| Missing `apps/desktop/build/` icons dir | electron-builder falls back to default Electron icons — acceptable for alpha; branded icons deferred |
| Existing OrkWorks uninstall entry | The Windows smoke test refuses to launch NSIS when an OrkWorks installation is registered in either per-user or per-machine uninstall registry data |
| Post-install verification failure | The uninstaller is not invoked, and the installation directory remains available for diagnosis |
| Windows installer or uninstaller fails | The Windows build fails before artifact upload, with the failing executable or installed path in the log |

## Future Upgrades

When moving beyond alpha:
- Add code signing + notarization config (Apple Developer account, Windows code signing certificate)
- Add `@electron/osx-sign` and `@electron/notarize`
- Switch to `electron-updater` + a release server for auto-update
- Add a checksum file per artifact (SHA256)
- Add an ADR for the release strategy

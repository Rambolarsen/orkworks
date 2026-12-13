---
type: Validation Report
title: Peon capture export qualification
description: Source processing inventory and packaged macOS worker evidence for one-shot Peon evaluation capture.
tags: [orkworks, peon, privacy, qualification]
---

# Peon capture export qualification

[ADR 0135](../adr/0135-defer-peon-capture-writes-until-commit.md) permits one
owner-confirmed capture of an already authorized Peon output attempt for
evaluation. The production capture gate is closed. This inventory describes
the source paths that would handle a capture after qualification. The package
fixture below exercises only the file handoff with a fictional JSON packet.
[Issue #1077](https://github.com/Rambolarsen/orkworks/issues/1077)

## Source processing inventory

The intended purpose is to let the workspace owner inspect an exact evidence
window and, if they explicitly export it, assess whether the resulting
observation was supported, current and useful. Terminal output and candidate
text may include information about the operator, collaborators, customers or
other people mentioned in the session. Treat the packet as sensitive even
after the source sensitivity checks. The one-shot path introduces no additional
provider invocation or recipient. Ordinary Peon inference follows its existing
provider approval, destination and retention rules.
[Capture design](../superpowers/specs/2026-12-04-peon-one-shot-evaluation-capture-design.md)
· [Provider controls](../../specs/gdpr-provider-controls.md)

| Data and custody | Trigger and access | Retention and removal |
| --- | --- | --- |
| In-memory binding and exact packet. The binding holds workspace, session and runtime identity and grant information. The packet holds prepared rows, parsed candidates, attempt and provider/model metadata, a capture alias, timestamp and digests. | The qualified debug inspector requires an exact live selection and native owner confirmation. Only one newly prepared and authorized output attempt can claim the slot. The privileged desktop process uses the local sidecar API. The selected inspector receives text only on explicit preview. | The arm lasts up to five minutes, including the attempt. The ready packet lasts up to ten minutes after completion. An eight-second continuation lease adds an independent bound, with up to sixteen seconds of remote eligibility after renewal stops if one renewal is in flight. Discard, expiry and relevant lifecycle changes withdraw access. Export consumption releases the slot and moves exact bytes to desktop main and then to the one-shot worker's memory. |
| Private staging file in the owner-selected destination directory. The worker gets the path and packet over process-local pipes. | Explicit Save preflights a new path and an empty stage before consumption. Consumed bytes stay in memory until the helper accepts the complete commit. The macOS worker requires local ownership-enforcing APFS, a directory owned by the current account with mode `0700` and no extended ACL, and a private `0600` stage. | Before commit, orderly cancellation closes the pipe and lets the worker remove the empty stage. Forced worker termination can leave an empty stage before commit and partial or complete bytes after commit. The owner manages the selected folder, including any interrupted stage. App-managed expiry covers only the in-memory slot. |
| Published exact JSON at the owner's selected location. | A complete stage is published by atomic no-clobber rename after the explicit commit. The copy belongs to the current OS account. The owner controls the location, any subsequent sharing and any external copies. | OrkWorks session deletion does not govern this file. The owner can inspect or remove the copy and is responsible for any sharing or downstream retention. If the receipt is lost after commit, the outcome is unknown and the app offers no automatic retry. |

After an interrupted Save, the owner can inspect the chosen folder for the
intended export and hidden `.orkworks-capture-*.tmp` files. Confirm a file's
origin before removing it. Treat a leftover stage as sensitive until its
contents are known.

The capture path excludes its own packet, destination and preview copies
from routine OrkWorks logs, session history, telemetry and backups by design. This custody model gives no
secure-erasure guarantee for memory, swap, OS crash state, snapshots, exported
copies or interrupted staging files. Before activation, the applicable roles,
processing basis and request handling for other people whose data appears in
the terminal still need owner privacy review. A copy shared outside the app
needs its own destination and retention assessment.
[GDPR readiness inventory requirements](../../specs/gdpr-readiness.md#1-establish-the-processing-inventory)

## Synthetic sidecar custody check

The Rust test `peon_runtime_capture_binds_prepared_attempt_and_exact_grant`
runs an ordinary Peon output attempt through the admitted loopback provider in
a disposable workspace. It verifies that the ready packet contains the
synthetic row, the exact received prompt digest and the parsed candidate. The
synthetic row serves as a marker. The provider's ordinary observation cites a
different row.

The test looks for the synthetic row and capture alias in the routine Peon
diagnostic snapshot, fixture paths and files in the temporary workspace and
privacy stores. It scans the files while the packet is ready and again after
the runtime stops. A logging sentinel verifies the child process's diagnostic
sink is active. Its stdout and stderr contain no synthetic row marker. The
test also verifies that lifecycle invalidation revokes preview, an old grant
cannot supply capture proof after reapproval, and a blocked attempt sends
no extra provider request.

This check covers the stores created by the isolated sidecar fixture. Packaged
desktop storage, support bundles and whole-OS crash behavior require their own
evidence.

## Packaged macOS fixture

From the repository root, build and run against a disposable macOS arm64 app
bundle. Use the project's pinned Node version and the local APFS temporary
directory. The fixture runs in the bundle's Electron Node mode, loads
`privateCaptureExport.js` from its `app.asar`, and launches only its bundled
`orkworksd` in worker mode. The test uses its own temporary directory and
cleans it after checking the outcome.
[Fixture](https://github.com/Rambolarsen/orkworks/blob/main/apps/desktop/tests/fixtures/privateCaptureExportPackaged.cjs)

```sh
cargo build --locked --release --manifest-path crates/orkworksd/Cargo.toml
pnpm --dir apps/desktop install --frozen-lockfile
pnpm --dir apps/desktop build
CSC_IDENTITY_AUTO_DISCOVERY=false pnpm --dir apps/desktop exec electron-builder \
  --mac --arm64 --dir --publish never \
  --config.mac.forceCodeSigning=false --config.mac.notarize=false
env -i ELECTRON_RUN_AS_NODE=1 apps/desktop/release/mac-arm64/OrkWorks.app/Contents/MacOS/OrkWorks \
  apps/desktop/tests/fixtures/privateCaptureExportPackaged.cjs
```

The assertions cover acknowledged exact-byte publication of the original
private stage, precommit pipe closure and cleanup, and `SIGKILL` of the
fixture's worker after the ready acknowledgement but before commit.
The forced-exit case checks that the original inode is still empty, plus account ownership,
single link, `0600` mode, absence of extended ACL entries, and absence of the
final destination.

## Commit-only write package results

On 2026-12-12, all three cases passed twice with the locally packaged OrkWorks
0.3.0 arm64 bundle on macOS 27.2.1, using Electron 45.5.0 and embedded Node
24.22.3. Release signing and notarization were skipped. The source used base
`41164b33d2199f44076fa73a784a8cf2e529c678` with the reviewed changes under
`apps/desktop` and `crates/orkworksd`, whose Git binary diff SHA-256 was
`af32ed56573491509cb8585a6a30bdffc87e0bd05e9330c8b199395c0d0ce1b5`.

- `app.asar` SHA-256 `5f1c9d6cdde101ab444e0de4866c13d66c09981b58339f077027f96661f86a7d`.
- Bundled `orkworksd` SHA-256 `753bacc0a46986ccbea04ec2ae8d043d18f1c11c0e4bb4742f4d25d43a8fc61d`, matching the release-build worker.
- Commit published the original stage with the exact synthetic bytes.
  Precommit pipe closure removed the empty stage. Forced exit after ready
  left the original private stage at zero bytes, with no final destination.
- The base desktop client paired with the current release worker and the
  current desktop client paired with the base worker both refused the
  path-only preflight. Neither proceeded to packet transfer. Both workers
  removed their empty stages after the clients closed their input.

## Forced worker exit after sync

On 2026-12-13, two synthetic macOS 27.2.1 arm64 runs exercised worker
termination after the stage had been synced and before the final rename.
The temporary Rust harness copied the writer and the worker entrypoint
and transport from source `92b36a2e21ac8df0938a9d695aa5c5a66aa086ec`. It used
Rust 1.96.0, `libc` 0.2.186, `serde_json` 1.0.150 and `uuid` 1.23.3 with
`v4`. The harness called the existing one-shot worker entrypoint with
the same packet bound. Node 22.24.0 ran the unmodified desktop export
client with its TypeScript types stripped.
[Writer](https://github.com/Rambolarsen/orkworks/blob/92b36a2e21ac8df0938a9d695aa5c5a66aa086ec/crates/orkworksd/src/peon_evaluation_capture/private_export.rs)
· [Desktop client](https://github.com/Rambolarsen/orkworks/blob/92b36a2e21ac8df0938a9d695aa5c5a66aa086ec/apps/desktop/electron/privateCaptureExport.ts)

The instrumented copy inserted a single `raise(SIGSTOP)` immediately after
the stage's post-sync verification and before `rename_exclusive`. The host
made a new account-owned `0700` APFS destination directory for each run
and checked that the original stage was empty after readiness. It used the
desktop client to send commit and close the input. Once the child was
stopped at the test point, the host checked the stage and sent
`SIGKILL` to that child.

- In both runs, the original stage held all 77 synthetic bytes after the
  kill. Its device and inode matched the empty stage. The file had mode
  `0600`, the current account as owner, a single link and no extended ACL.
- The intended destination was absent and the client reported `unknown`.
  A separate explicit request with a fresh synthetic packet and filename
  succeeded through the unmodified worker. The old stage survived with its
  exact bytes until the test owner removed it.
- Control worker SHA-256
  `909b6a4a2beef379ef23052cb4310d74b1706d04e65ccf54ed208c996d64105c`.
  Paused worker SHA-256
  `8c769515f42ff4b61005627003689b6497f920efb9b7251331a951fc8c614662`.

This probe records a complete stage after an instrumented process
interruption. Incomplete writes, signed-bundle behavior, power loss and
whole-OS recovery still require evidence.

## Original package results

On 2026-12-12, all three cases of the original precommit staging fixture passed against a locally packaged
OrkWorks 0.3.0 app bundle from source
`9eb2f4adbfe3e3d439c1de0ab5ea96628ad00103`, on macOS 27.2.1 arm64 with
Electron 45.5.0 and embedded Node 24.22.3. The bundle used the project packaging
configuration with release signing and notarization skipped.

- `app.asar` SHA-256 `3d92d3e8170f1ae1bf36f6f00f690cca412440f80be7ab39902a44855f2fe8ac`.
- Bundled `orkworksd` SHA-256 `abf13d6f81b9d71db8a47198afb3d75201802a5b88bfabac37d35e2c5de12a0e`, matching the release-build binary.
- Package publication preserved the staged inode and exact payload. Closing
  the precommit pipe removed the stage. Forced worker termination left the
  exact payload in the private stage with the final destination absent.
- As a negative control, the fixture refused to run with the unpackaged
  Electron executable because its bundled worker was absent.

## Native Save and lifecycle fixture

The qualification app uses the same compiled Save adapter, capture IPC,
preload and release worker as the ordinary macOS package. It has its own
entrypoint and app identity. Its renderer drives the published preload
methods for a fictional session. The test runtime supplies synthetic
authority and packet responses. Native Save uses the regular disclosure
and JSON filter. The fixture prefills the disposable path and refuses any
other path before worker preflight. [Electron native dialog API](https://www.electronjs.org/docs/latest/api/dialog#dialogshowsavedialogwindow-options)

Run the ordinary package build above in a disposable source copy. Keep that
bundle for the closed-gate and artifact comparison. Stage the fixture files
only in the disposable copy, then build the separate qualification app.

```sh
qualification_root=$(mktemp -d /private/tmp/orkworks-native-save.XXXXXX)
cp apps/desktop/tests/fixtures/peonSaveQualification.cjs \
   apps/desktop/tests/fixtures/peonSaveQualification.html \
   apps/desktop/tests/fixtures/peonSaveQualificationRenderer.js \
   apps/desktop/dist-electron/
CSC_IDENTITY_AUTO_DISCOVERY=false pnpm --dir apps/desktop exec electron-builder \
  --mac --arm64 --dir --publish never \
  --config.mac.forceCodeSigning=false --config.mac.notarize=false \
  '--config.productName=Peon Save Qualification' \
  --config.appId=ai.orkworks.qualification.peonsave \
  --config.extraMetadata.name=orkworks-peon-save-qualification \
  '--config.extraMetadata.productName=Peon Save Qualification' \
  --config.extraMetadata.main=dist-electron/peonSaveQualification.cjs \
  --config.directories.output=qualification-release
mkdir -m 700 "$qualification_root/Installed" "$qualification_root/runs"
mkdir -m 700 "$qualification_root/runs/profile"
ditto 'apps/desktop/qualification-release/mac-arm64/Peon Save Qualification.app' \
  "$qualification_root/Installed/Peon Save Qualification.app"
```

Start one case per launch. Select **Export synthetic capture** and interact
with the native sheet. Use **Cancel** for `cancel` and confirm the prefilled
destination for the other Save cases. Run `restart` after the interrupted
main case with the same profile. The fixture writes content-free receipts in
each case directory. The host verifies the killed process and the remaining
files in the exit case.

```sh
qualification_case=cancel
env -i ORKWORKS_PEON_SAVE_ROOT="$qualification_root/runs" \
  ORKWORKS_PEON_SAVE_CASE="$qualification_case" \
  "$qualification_root/Installed/Peon Save Qualification.app/Contents/MacOS/Peon Save Qualification" \
  "--user-data-dir=$qualification_root/runs/profile"
```

| Case | Expected result |
| --- | --- |
| `cancel`, `refused` | Cancel the native sheet or choose the fixture's ineligible directory. No consume or publication, and explicit preview still available. |
| `saved` | One explicit consume and commit. The chosen file contains the exact synthetic packet with mode `0600`. |
| `workspace`, `document`, `window` | Stop after the worker acknowledges an empty stage. Change the fixture workspace, replace its actual Electron document or destroy its actual window. There is no commit, destination file or remaining stage after worker exit. |
| `exit`, `restart` | Kill the qualification main process after the empty-stage receipt and before dispatch. Check for closed-pipe cleanup and absence of an export. Relaunch with the same profile and verify that a trusted selection succeeds and its old capture is unavailable. |
| `unknown` | Confirm the native sheet. Allow exact-byte publication and a clean worker exit, and intercept only the success byte. The real client reports an unknown outcome and the fixture observes one commit. |

## Observed native Save results

On 2026-12-12 all nine cases passed on macOS 27.2.1 arm64 with Electron 45.5.0
and embedded Node 24.22.3. The unpacked qualification app ran from a separate
disposable installation. The source base was
`f1a6c40420e77c7c100e04bcae34caeff6dc193d`, with desktop Git binary diff
SHA-256 `5ab3b1ff0cd0956794e55a4460a46f5eb1d2f41e187af6f04b05b3a44625cd54`.

| Observed boundary | Result |
| --- | --- |
| Native Cancel and refused path | Cancel and selecting the `0755` fixture directory left the preview available. The refused worker exited with code 1 and no signal. Neither case consumed or published. |
| Native Export | The chosen destination contained the exact synthetic JSON with mode `0600`, after one consume and one commit. |
| Workspace, document and window loss | The worker reached the empty stage. The synthetic workspace was invalidated, the Electron document navigated, or the actual window was destroyed. Each worker exited without a commit, destination file or surviving stage. The workspace case also rejected the subsequent preview. |
| Abrupt main exit and restart | The main process exited with status 137 after the empty-stage receipt and before dispatch. The selected directory was empty after relaunch. The renderer successfully selected the synthetic session in the same account-owned `0700` profile, and preview then returned unavailable. A scan for the synthetic packet marker in that profile found no match. |
| Lost success acknowledgement | The native worker published the exact packet once and exited with code 0. The fixture dropped one success byte. The real client reported an unknown outcome, with no second commit and no remaining preview. |

The desktop automation connection timed out before interacting on the first
attempt and again after the window-destruction case. A fresh disposable app
identity was used for the last three cases. Both qualification identities
used identical ASAR and worker bytes.

- Ordinary `app.asar` SHA-256 `cc9a915218210fccc98f509b73216336805aa41e29728dba4a953999ef0e0516`.
- Qualification `app.asar` SHA-256 `d08525198fcf7dc360dba35caf5972ce6043ab7e9ce7705faa5b14d49f061e56`.
  Bundle identifiers were `ai.orkworks.qualification.peonsave` and
  `ai.orkworks.qualification.peonsave.retry`.
- Bundled `orkworksd` SHA-256 `2bb1c058a3bd6d488245cb9ee6a2c1fc6e76d74ae360ff6cb4d9133c3d239fda`
  in all three bundles.
- The compiled dialog adapter, capture IPC, export client and preload matched
  across all bundles. The ordinary archive used the production entrypoint,
  retained its closed capture gate and excluded the qualification files.

### Final fixture startup check

The automation tool also started one unconfigured copy of the disposable app
during reattachment. That copy and its helpers were stopped. The final
qualification bundle exits when the fixture configuration is missing and
uses distinct package name and product name metadata. The final fixture-only
changes preserve the workflow used in the nine cases above.

The final bundle had identifier `ai.orkworks.qualification.peonsave.isolated`.
Its ASAR SHA-256 was
`97aa0be88089862f6b1c3c1cf945043e35221b70a5668636b57560cc62c97810`
and the reviewed desktop Git binary diff SHA-256 was
`9c8e7d3dd1a0a8652ba0e10ef1d70e7ee96605598d231cd68957a936aee32e37`.
An unconfigured invocation exited with code 1. The configured restart and
real native Save smoke tests both passed. The same four compiled modules
and worker bytes matched the ordinary archive.

## Packaged desktop custody probe

Run this probe from the repository root after building and copying the
separate synthetic qualification app from the fixture above. Use the
checkout that built the bundle.

```sh
node apps/desktop/tests/fixtures/peonSaveCustodyProbe.mjs \
  "$qualification_root/Installed/Peon Save Qualification.app"
```

The probe verifies the disposable bundle identifier and ASAR entrypoint
before starting Electron. It uses the same fresh private profile for both
launches and captures process output. The first launch asks for a preview through
the ordinary compiled preload and IPC handlers. The fixture renderer checks
the synthetic row, places it in the document, discards the capture, and
checks that a fresh preview is refused. The fixture main process observes one
preview and one revocation with zero export consumes or commits. The second
launch selects the same synthetic session and confirms preview is unavailable.

After each process exits, the probe scans the owned profile, case directories
and receipts, plus the captured stdout and stderr, for the row marker and
capture ID in UTF-8 and UTF-16LE. It inspects regular files and entry names
without following symlinks and requires actual Electron profile files.
Successful runs print file counts and remove their temporary directory.
Failure preserves the temporary directory for inspection.

The fixture supplies synthetic sidecar replies and confirmation and runs
a fixture document. The probe covers this desktop boundary and its
temporary files and process output. Production sessions, the ordinary
application renderer, support bundles, external logs and OS-managed memory
or crash snapshots require separate evidence.

### Observed packaged custody results

On 2026-12-13 both launches passed on macOS 27.2.1 arm64 with Electron 45.5.0
and embedded Node 24.22.3. The fixture ran from a separate temporary
installation with release signing and notarization skipped. The source
base was `3dbc9249cc7381ec59fa328495340af8452fc3c8` and the reviewed desktop
Git binary diff SHA-256 was
`b6eac9e1820f74304fc049996e4200c916f3bc4297e92e7acbd9fe7789a483d2`.

- The first launch verified one preview and revocation, with neither a
  Save sheet nor export worker. The second launch reported no preview.
  The scan found neither marker in 56 files after discard and 60 after
  restart, including 55 and 58 real profile files respectively. Neither
  captured process stream contained a marker.
- A synthetic bundle mislabeled with the production entrypoint failed
  preflight before spawn. A separate scanner control detected both markers
  in a file and an output buffer in UTF-8 and UTF-16LE.
- Ordinary and qualification `app.asar` SHA-256 values were
  `752c0bd08867e0cefda8e4767be952f17dedd4804f1da03a29307f6b64562116` and
  `cb22a371418756cea2ca976ebee10281c7d5616bc08fb211fa630aa445709942`.
  The compiled IPC, Save adapter, export client and preload matched.
  Both used the same bundled worker with SHA-256
  `a8b5a03e213538e72812e8a5381cc2cecad8825044e4665b92c048c1d6b1f297`.
  The ordinary archive retained the production entrypoint and closed
  capture gate and excluded the fixture files.

## Signed macOS install and manual upgrade

Start with the release runbook's fresh DMG smoke. It covers the release
checksum, native trust checks, Finder launch and bundled sidecar startup in a
disposable Apple Silicon macOS account. Record the exact release run and
attempt or tag, source SHA and asset digest.
[Fresh DMG smoke procedure](../agents/release-signing.md#fresh-macos-dmg-installation-smoke)

The candidate's frozen source must include the native Save fixture change.
Check ancestry from the repository with
`git merge-base --is-ancestor 48e8b8e1a371bb7c4311fb844ba38043d2484d6c "$CANDIDATE_SHA"`.
[Native Save prerequisite commit](https://github.com/Rambolarsen/orkworks/commit/48e8b8e1a371bb7c4311fb844ba38043d2484d6c)

1. In a separate disposable account or clean VM snapshot, verify and install
   the earlier trusted DMG through the same procedure. Record the baseline
   artifact and trust outcomes alongside the candidate. Use an earlier build
   in the intended release channel. A missing or unverified baseline leaves
   the upgrade incomplete.
2. Open a disposable workspace with the baseline and save a distinctive
   benign setting supported by both builds, such as the appearance theme.
   Confirm the setting survives a baseline relaunch, then quit normally.
   Use an account without coding-tool sessions or real provider credentials.
3. Replace the test installation with the candidate from its verified DMG,
   keeping the same test account, app location and workspace. Repeat the
   installed app and sidecar trust checks. Launch from Finder and confirm the
   recorded setting is retained, the fixture workspace opens, and the
   running sidecar belongs to the candidate installation. Check in provider
   privacy settings that Peon has no approval. Repeat the state and process
   checks after a normal quit and relaunch. Use the archive check below for
   evidence that capture remains disabled after the upgrade.

After quitting the installed candidate, check its archive and exercise its
bundled export worker with the source-matched synthetic fixture. Run from the
checkout of the release's frozen source. Set `APP_PATH` to the installed
`OrkWorks.app` in the disposable account. Stop if a check fails.

```sh
(
  set -eu
  resources="${APP_PATH:?Set APP_PATH to the installed OrkWorks.app}/Contents/Resources"
  app_binary="$APP_PATH/Contents/MacOS/OrkWorks"
  shasum -a 256 "$resources/app.asar" "$resources/orkworksd"
  env -i ELECTRON_RUN_AS_NODE=1 "$app_binary" - <<'NODE'
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const archive = path.resolve(path.dirname(process.execPath), "../Resources/app.asar");
const manifest = JSON.parse(fs.readFileSync(path.join(archive, "package.json"), "utf8"));
assert.equal(manifest.main, "dist-electron/main.js");
const main = fs.readFileSync(path.join(archive, manifest.main), "utf8");
assert.match(main, /qualified: \(\) => false,/);
for (const file of [
  "peonSaveQualification.cjs",
  "peonSaveQualification.html",
  "peonSaveQualificationRenderer.js",
]) {
  assert.equal(fs.existsSync(path.join(archive, "dist-electron", file)), false, file);
}
console.log("Production entrypoint, closed capture gate and fixture exclusion verified");
NODE
  env -i ELECTRON_RUN_AS_NODE=1 "$app_binary" \
    "$PWD/apps/desktop/tests/fixtures/privateCaptureExportPackaged.cjs"
)
```

The archive check inspects the packaged production entrypoint without
executing it. If the gate's source form changes, review the compiled
`installPeonCaptureIpc` registration and update the assertion before using
it as evidence. The worker fixture uses synthetic bytes and exercises exact
publication, precommit pipe closure and forced worker exit with an empty
stage. It runs outside the desktop profile. The release job's packaged
privacy recovery receipt covers the provider authority store using one
packaged build and a synthetic provider. Keep that receipt alongside the
actual two-build upgrade and capture worker results.
[Release verification](../agents/release-signing.md#verification-evidence)

Record fresh install, upgrade and archive/worker outcomes on issue #1077.
Include macOS version and architecture, artifact identities and hashes,
pre- and post-upgrade observations, and any missing checks. Keep files and
logs with synthetic content in the disposable account. An incomplete
observation leaves its corresponding gate open.
[Issue #1077](https://github.com/Rambolarsen/orkworks/issues/1077)

### Local artifact rehearsal

On 2026-12-12, the archive and worker commands passed on macOS 27.2.1 arm64
with a locally packaged OrkWorks 0.3.0 bundle. The bundle used Electron
45.5.0 and embedded Node 24.22.3. Release signing and notarization were
skipped. The source was
`d74d12570b85e1d54465ded33e78378fe88e38c7`.

- `app.asar` SHA-256
  `c2a648555336909aeeddfbfdbaa751525b496d6b958f1d814f265e47d262b7b0`.
  The production entrypoint had the closed capture gate and excluded the
  three native Save fixture files.
- Bundled `orkworksd` SHA-256
  `0a604a076e018e0d371387acf5db94db67acf85062067d95d5135c744696ef20`.
  It matched the optimized vendored sidecar build. All three worker cases
  passed, including forced exit with an empty stage and no export.
- The packaged privacy fixture passed fresh authority-store startup,
  recovery from an invalid primary, recovery from a missing primary,
  preservation of a grant on ordinary startup, and global revocation. Its
  loopback provider recorded one explicit setup probe and zero unapproved
  generation requests.

The rehearsal ran the artifact checks against a single local bundle.
The signed DMG launch and two-build upgrade are pending.

## Qualification still required

The qualification app used a synthetic runtime and capture source, a
relocated app directory and local bundles built with release signing and
notarization skipped. Signed installer and upgrade evidence for the production
app, live capture privacy qualification, and OS crash behavior remain open.
Windows export remains unavailable in this source. Activation requires
explicit owner approval.

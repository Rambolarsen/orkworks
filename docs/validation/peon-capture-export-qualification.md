---
type: Validation Report
title: Peon capture export qualification
description: Source processing inventory and packaged macOS worker evidence for one-shot Peon evaluation capture.
tags: [orkworks, peon, privacy, qualification]
---

# Peon capture export qualification

[ADR 0131](../adr/0131-ephemeral-peon-evaluation-capture.md) permits one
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
| In-memory binding and exact packet. The binding holds workspace, session and runtime identity and grant information. The packet holds prepared rows, parsed candidates, attempt and provider/model metadata, a capture alias, timestamp and digests. | The qualified debug inspector requires an exact live selection and native owner confirmation. Only one newly prepared and authorized output attempt can claim the slot. The privileged desktop process uses the local sidecar API. The selected inspector receives text only on explicit preview. | The arm lasts up to five minutes, including the attempt. The ready packet lasts up to ten minutes after completion. An eight-second continuation lease adds an independent bound, with up to sixteen seconds of remote eligibility after renewal stops if one renewal is in flight. Discard, expiry and relevant lifecycle changes withdraw access. Export consumption releases the slot and moves the exact bytes to desktop main. |
| Private staging file in the owner-selected destination directory. The worker gets the path and packet over process-local pipes. | Explicit Save preflights a new path before consumption. Staging happens after consume. The macOS worker requires local ownership-enforcing APFS, a directory owned by the current account with mode `0700` and no extended ACL, and a private `0600` stage. | Before commit, ordinary cancellation closes the pipe and allows the worker to clean up. Forced worker termination can interrupt cleanup and leave the staged bytes locally in the selected directory. Application-managed expiry covers the in-memory slot. It provides no expiry or restart sweep for this file. |
| Published exact JSON at the owner's selected location. | A complete stage is published by atomic no-clobber rename after the explicit commit. The copy belongs to the current OS account. The owner controls the location, any subsequent sharing and any external copies. | OrkWorks session deletion does not govern this file. The owner can inspect or remove the copy and is responsible for any sharing or downstream retention. If the receipt is lost after commit, the outcome is unknown and the app offers no automatic retry. |

The capture path excludes its own packet, destination and preview copies
from routine OrkWorks logs, session history, telemetry and backups by design. This custody model gives no
secure-erasure guarantee for memory, swap, OS crash state, snapshots, exported
copies or interrupted staging files. Before activation, the applicable roles,
processing basis and request handling for other people whose data appears in
the terminal still need owner privacy review. A copy shared outside the app
needs its own destination and retention assessment.
[GDPR readiness inventory requirements](../../specs/gdpr-readiness.md#1-establish-the-processing-inventory)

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
fixture's worker after the stage-ready acknowledgement but before commit.
The forced-exit case checks the original inode, exact bytes, account ownership,
single link, `0600` mode, absence of extended ACL entries, and absence of the
final destination.

## Observed package results

On 2026-12-12, all three assertions passed against a locally packaged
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

## Qualification still required

The native Save dialog and full selected-session lifecycle need packaged
end-to-end evidence. The macOS fixture covers a worker termination at one
specific boundary. Main-process and OS crashes, release signing and installation,
and postcommit receipt loss in an installed app require separate evidence.
Windows export remains unavailable in this source. Production activation
requires reviewed crash-residue handling, the privacy review above and
explicit owner approval.

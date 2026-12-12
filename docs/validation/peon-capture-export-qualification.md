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

## Qualification still required

The native Save dialog and full selected-session lifecycle need packaged
end-to-end evidence. The macOS fixture covers a worker termination at one
specific boundary. Main-process and OS crashes, release signing and installation,
and postcommit receipt loss in an installed app require separate evidence.
Windows export remains unavailable in this source. Production activation
requires the privacy review above and explicit owner approval.

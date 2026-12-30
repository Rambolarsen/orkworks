# OrkLore runner inventory and local recovery contract

> Historical first-attempt exercise. Follow the [reported workflow outcomes](orklore-research.md#reported-workflow-outcomes)
> for new development. Existing restrictions on live use and runner execution remain in place.

**Blocked for prototypes · [#4147](https://github.com/Rambolarsen/orkworks/issues/4147)**

The [local producer](orklore-producer.md) needs one independently installed
runner per target. The inventory below selects the first macOS VM component
to evaluate. Neither platform has a complete runner build. Do not launch
a guest, open a study store or accept a participant on this evidence.
The recovery design below is for review under
[ADR 0167](../docs/adr/0167-orklore-local-authority.md).

## Build inventory

These are observations from 2026-12-28. Preserve them when another build is
assessed. Make a separate immutable record for each new target and build.
Any unknown, mismatch or substitution blocks that target.

### From inventory to a qualification run

1. **Before either prototype**, reviewers must accept the storage design,
   the test plan and a complete build manifest for each target under test.
   Record the host OS and VM backend builds, controller source revision,
   binary SHA-256 and verified signer, separate guest kernel and image
   SHA-256 values, interpreter and dependency versions, suite SHA-256,
   message formats and limits, exact privileges and shutdown procedure.
   Freeze the reviewed inputs. A change requires a new manifest and
   requalification. Never substitute the component inventory below.
2. **After that review**, run the two independent synthetic exercises
   against disposable profiles only. Record actual privileges, shutdown
   behavior, failures and recovery as results linked to the frozen inputs.
   A failed run blocks progression. Actual outcomes belong to the results,
   so the first run does not depend on its own success.
3. **Before joining the exercises**, require passing storage and runner
   results on the same target builds. Then run the producer's full synthetic
   matrix, including both freezes and withdrawal. Participant enrollment
   and transfer remain separate decisions even if every check passes.

### Apple silicon macOS

| Component | Evidence |
| --- | --- |
| Host | arm64 macOS 27.2.1, build 26B131. Virtualization.framework bundle version 308.2.7. The host reports hypervisor support. |
| VM process selected for evaluation | Universal `vfkit` v0.6.1 installed alongside Podman 5.8.2. SHA-256 of the entire executable is `9efae7452f740f9ecabe93d1a9c4cdab0c56000ae3b9a8456b76023854811693`. |
| Signing evidence | Strict verification passed for all architectures. Identifier `vfkit`, Developer ID Application Red Hat, Inc., team `HYSCB8KRL2`. Entitlements include virtualization and both network client and server. |
| Source correspondence | [Upstream v0.6.1](https://github.com/crc-org/vfkit/tree/97c536487a40f137bc12d6561aa70625a54a4b08) identifies the release source. The installed binary has no verified build provenance tying it to that revision. |
| Missing | Signed controller and its source revision, tested XPC peer requirements, arm64 Linux guest kernel and image, interpreter and dependencies, host assertion build, tested privileges and teardown evidence. |

Reproduce the local binary checks against the reviewed installation before
any later qualification. Never resolve the executable through a checkout.

```sh
vm=/opt/podman/bin/vfkit
codesign --verify --strict --all-architectures -R='anchor apple generic and identifier "vfkit" and certificate leaf[subject.OU] = "HYSCB8KRL2"' "$vm"
codesign -d --entitlements - "$vm"
shasum -a 256 "$vm"
```

The [device interface](https://github.com/crc-org/vfkit/blob/97c536487a40f137bc12d6561aa70625a54a4b08/doc/usage.md)
maps a guest socket to a host Unix socket. Require a fresh private socket
directory for each guest, one host-initiated connection, no REST service,
no network device, no host shares and no inherited study handles. Verify
the effective device list and that the guest cannot reach another service.
The signature and entitlement list cannot establish these properties.
Reject the build if the controller cannot bind the socket to this guest.
Only the controller may use the authenticated XPC study connection.

### Windows x64

Target Windows 11 Pro or Enterprise with Hyper-V and a disposable Linux
x64 guest. No Windows host or guest artifact was available for inspection.
Require a separate manifest with the OS build, Hyper-V component versions,
signed controller image digest, signer and source revision, pinned kernel,
image, interpreter, dependencies and host suite. Bind one Hyper-V socket to
the reviewed VM and service. Verify that the guest has neither a virtual
network adapter nor access to host shares, other services or the study
named pipe. Record exact privileges and teardown results. A Windows Server
CI run of the Python fixture cannot supply this evidence.

### First synthetic case for both targets

Use the [invented addition case](https://github.com/Rambolarsen/orkworks/blob/f697d44aaf464a3172d0d005bb6075a14d2df8bb/scripts/orklore/fixture_runner.py)
as a reproducible input. The SHA-256 of the correct candidate bytes is
`1c3eafab9aa411fd3674bb233f9447d5e0d8b808c79c2b22fe7d721729c30f46`.
The old in-process suite loads candidate code and trusts its exit status.
Exclude it from the trusted controller.

For qualification, the host owns one assertion, `add(2, 3) == 5`. Send only
the two inputs. Accept exactly one bounded integer response and require
completion of the host assertion. Limit each direction to one frame of at
most 64 bytes, with a ten-second response deadline after dispatch. Reject
extra frames, truncation, invalid types and timeouts as unknown. A valid
wrong value is a known failure. Neither stdout nor a process exit can pass
the check. A correct answer demonstrates only this single case.

Keep the accepted submission and check reservation on the host. Bind
study events to the authenticated generation, task and ordered positions.
Allow only the four [evidence kinds](orklore-evidence.md), with one version
and a maximum of 4 KiB per event. Reject unknown fields before persistence.
Missing producer evidence invalidates the pair. Stopping observation leaves
ordinary verification alone. After a check, the runner closes the channel,
stops the guest, verifies exit and removes scratch data before reuse of the
host. Any uncertain shutdown blocks further qualification. Record the final
wire format, exact controller and suite digests and observed behavior in
each build manifest before treating these proposed limits as tested.

## Offline component evidence

[#4153](https://github.com/Rambolarsen/orkworks/issues/4153) adds evidence
to the original inventory. Both targets remain blocked. No guest was
booted, converted, configured or connected to OrkWorks.

### Guest source selection

Use the dated [Ubuntu Server 24.04 LTS release 20261213](https://cloud-images.ubuntu.com/releases/noble/release-20261213/)
as the base for evaluating arm64 on Apple silicon and amd64 on Windows x64.
For each architecture the [pinned input list](https://github.com/Rambolarsen/orkworks/blob/main/scripts/orklore/inputs/SHA256SUMS)
covers the disk image, package manifest, generic kernel and initial RAM disk.
Both package manifests list Python 3.12.3-1ubuntu0.18 and the generic
kernel package 6.8.0-155.155. Neither manifest identifies a guest test agent.

All eight streamed files matched the published SHA-256 values. The
[release checksums](https://cloud-images.ubuntu.com/releases/noble/release-20261213/SHA256SUMS)
and [boot file checksums](https://cloud-images.ubuntu.com/releases/noble/release-20261213/unpacked/SHA256SUMS)
passed detached signature verification against the
[Ubuntu cloud signing key](https://ubuntu.com/docs/public-images/public-images-how-to/verify-image-checksum/)
`D2EB44626FDDC30B513D5BB71A5D6C4C7DB87C81`. Recheck both original
signatures and match every pinned filename before preparing a guest.

The pins describe upstream bytes only. Verify target disk and kernel formats,
remove unnecessary services and provision the fixed guest endpoint offline.
Record new digests for every converted disk, decompressed kernel, modified
image and added dependency. Verify the actual boot chain independently,
including which kernel runs. A matching source hash cannot prove that a VM
booted those bytes or that host services are inaccessible.

### Standalone assertion build

The [offline assertion](https://github.com/Rambolarsen/orkworks/blob/main/scripts/orklore/host_assertion.rs)
uses an eight-byte request containing two big-endian signed 32-bit integers,
2 and 3. The only valid response consists of the byte `0x69` followed by
one big-endian signed 32-bit integer. The assertion expects 5. Other
well-formed integers fail. Missing completion, an unexpected tag, extra
bytes and partial responses stay unknown.

A future trusted controller must supply the entire response and elapsed
monotonic time from dispatch through clean end of stream. Stop reading and
reject on the first excess byte. Never pass a truncated prefix as complete.
Require completion strictly before ten seconds. The standalone library
checks that supplied duration. It cannot enforce an I/O deadline, identify
a sender or authenticate completion.

| Repeated local build | SHA-256 |
| --- | --- |
| Rust assertion source | `5847421eea73fd8ca4d34accb7c2259dadd2911260c65339fadf4feb44dd7919` |
| Unsigned Rust library, aarch64-apple-darwin, rustc 1.96.0 (ac68faa20) | `7539ec7e8409ca5a74b9b57bde91188c938eb924d288e880c3917c432b620397` |

Two [local builds](https://github.com/Rambolarsen/orkworks/tree/main/scripts/orklore#offline-host-assertion)
from different checkout paths produced identical library bytes after
remapping the build root and fixing the output filename. The library is only the assertion.
A complete manifest still needs a signed controller with source and binary
pins, tested privileges, native peer checks, final guest and suite builds
and shutdown evidence. Windows also needs its own host and VM build record.

## Offline controller and guest builds

[#4162](https://github.com/Rambolarsen/orkworks/issues/4162) adds offline
build evidence. Both targets remain blocked for execution. The controller
and the two guest images have never communicated. These hashes identify
one local build. A new signature or different toolchain requires fresh pins.

### Host components

The [Rust executable](https://github.com/Rambolarsen/orkworks/blob/main/scripts/orklore/offline_controller.rs)
uses bounded in-process channels with an explicit end marker. It starts
the clock before sending the fixed request, rejects a sixth reply byte
and requires completion before the original deadline. A disconnected
channel yields unknown. Its self-test uses a preloaded reply and checks
the outgoing bytes. It cannot establish guest identity or real transport
completion. The assertion source pin above still applies.

| Artifact | SHA-256 |
| --- | --- |
| Controller source | `d42f69ea7be97239b8ebc1e38e36e6b275b5705ed45168e77f1789f01e72e2ee` |
| macOS arm64, ad hoc signature | `a82d73ab613a4039cfad6c6c9c9e5287f2f7ca010df1fdbfa60402dbd0f2db1d` |
| Windows x64 GNU cross-build, unsigned | `002b41953c6339c0b6a55b6e7b046495bcdcac7db7f04bcc179cc5ada3f1ac3a` |

Both use rustc 1.96.0 and optimization level 2. The macOS executable passed
strict local signature verification as `org.orkworks.orklore.offline` and
ran its self-test. Its ad hoc signature has no Team ID. The Windows build
used Zig 0.14.1 as the MinGW linker with libc and pthread linkage. Only its
PE architecture was inspected locally. Native CI builds from source exercise
the same tests and do not attest to either binary.

### Guest components

The [offline builder](https://github.com/Rambolarsen/orkworks/tree/main/scripts/orklore#prepare-the-two-linux-images)
uses the signed source inventory above. It decompresses the arm64 kernel,
keeps the amd64 bzImage and replaces the upstream initial RAM disk with a
deterministic newc archive. Each contains 163 files selected for the
interpreter, libraries, driver loading, three matching transport modules,
the endpoint and the pinned addition case. No ordinary Ubuntu service
manager, SSH daemon, cloud provisioning or shell is included.

| Target | Kernel SHA-256 | Initramfs SHA-256 |
| --- | --- | --- |
| arm64 | `1245bde3616020288f7ed6a823640c3207c58c67212287c139665141f95558aa` | `6580b71c50405a71ccf07a6e9cec76b132a50caded13e11e83b27757e4299486` |
| amd64 | `83c9ad01c3198d234cdf451e416bb10f969c369b04855be1b5bcf9133b0c13cd` | `36e2081f4f572af6a2b37dbea27e47c5c98823b7d5c29ff8eb88bec7fc963b26` |

The intended guest init loads the transport drivers, drops supplementary
groups and switches to UID and GID 65534 before importing the fixed case.
A single guest socket on port 4162 accepts one request. The host must
finish sending before reading a response. The guest expects exactly eight
bytes through EOF, returns a tagged integer when representable and waits
for external disposal. The guest never receives the expected answer.

Static checks cover ELF architecture, loader permissions and library presence, archive
contents and the addition case digest. They do not prove Linux startup,
driver loading, privilege changes, transport isolation or termination.
Before any boot, review native signing and peer verification, boot media
and configuration, device restrictions and guest disposal under the
existing build gates. The Windows target still needs a compatible boot
medium and VM-specific service binding. No study authority is present.

### Compare the frozen offline bundle

The [independent inventory check](https://github.com/Rambolarsen/orkworks/tree/main/scripts/orklore#verify-the-archived-offline-build)
for [#4169](https://github.com/Rambolarsen/orkworks/issues/4169) covers
source revision `5bf694416aa428e84ef7e1510a13afdae6c74abb` and the exact
ZIP with SHA-256 `f8a96a0ef1f7d9475c431b34c414e2afee77358274e560a52befa44d186cbbc0`.
It compares the controller and assertion sources, guest inputs and build
scripts, both controller binaries, kernels, initramfs files and inventories.
The archived revision is the reviewed PR head before the squash merge.

Both platform records retain a null verified signer. The macOS host details
come from the recorded inventory. Windows host details remain unknown.
No host is probed by the checker. The records give reviewers a baseline for
detecting changed artifacts. They cannot satisfy the pre-prototype review
or the independent native qualification checks.

## Storage and recovery design

Use one dedicated, account-private study root on a local APFS or NTFS volume.
Exclude network, removable, redirected and synchronized roots. Verify the
owner, ancestors and volume identity through retained handles. Refuse links,
reparse points, extra file links, unexpected entries and unsafe inherited
access. Never follow an untrusted entry during cleanup. Require owner-only
directories and files (0700 and 0600 on macOS, protected owner-only DACL
on Windows). Keep the root, writer lock and handles out of child processes.

Acquire the exclusive writer lock before inspecting study state. Hold it
and the root handle for the authority lifetime. Other clients use the same
authority. Contention never permits an independent writer. Recheck identity
and ownership at every publication and admission. On loss close all study
access, invalidate views and require recovery by a new exclusive owner.
Do not remove or replace the lock file during cleanup.

### Bounded records

These are proposed qualification ceilings in encoded bytes, including
headers. Check limits before allocation and before writing. Allow one
active generation and at most one staging file per replacement. Count
temporary files against a 32 MiB total. Reserve 64 KiB of that budget for
control and recovery writes. A logical reserve cannot guarantee free space.

| Record | Maximum | Lifetime |
| --- | --- | --- |
| Invitation preference | 1 KiB | Independent do-not-prompt flag until reset |
| Publication marker | 1 KiB | One generation and phase, through verified cleanup |
| Reviewed decision | 8 KiB | One local choice and profile until stop, invalidation, restart or expiry |
| Observation interval | 1 KiB | Open before eligible work, close only after independent totals reconcile |
| Evidence | 4 KiB per event, 8 MiB per window | Separate generation and window files, purge at each freeze |
| Counts and preview | 8 KiB together | Only reconciled counts survive a freeze, subject to the [local deadlines](orklore-producer.md#local-storage-limits) |

Use fixed file roles and opaque generation references. Never include paths,
commands or raw runner output in records. Unknown versions, invalid lengths,
over-budget writes or failed reconciliation block capture and invalidate
the pair. Never truncate a window or evict failures to fit. Ordinary work
continues. Marker and denial writes take priority over observations.

### Publication and removal

Use the [private staging pattern](https://github.com/Rambolarsen/orkworks/blob/6c91a66a16a2d524d21dc162df73889c902d3ce0/crates/orkworksd/src/metadata/atomic_write.rs)
with a new private file in the same directory. For each replacement, write
all bytes, flush, recheck ownership and pending cancellation, publish, apply
the platform barrier and verify the resulting identity and contents. A
visible replacement followed by an error is unconfirmed. Never roll back
to the prior permission or infer durable success from readback.

- **APFS.** Require a successful file [full flush](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fsync.2.html)
  before rename and a checked parent directory sync after namespace changes.
  Qualify ordering across power interruption. Close every owned reader
  before unlink. An absent name alone cannot prove an open reader lost access.
- **NTFS.** Use [FlushFileBuffers](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-flushfilebuffers)
  on the staged file and a same-directory write-through replacement.
  Keep root handles protected against replacement. The existing
  [Windows directory helper](https://github.com/Rambolarsen/orkworks/blob/6c91a66a16a2d524d21dc162df73889c902d3ce0/crates/orkworksd/src/durable_file.rs)
  returns success without a directory flush. Require separate creation,
  replacement and deletion durability evidence. Treat sharing violations
  and delete-pending handles as incomplete cleanup.

Publish pending marker, decision and complete marker in separate ordered
steps for a fresh generation. Recheck cancellation after every step. Only
the current process can issue the in-memory grant. Before the first eligible
admission persist an open interval. If that fails, suppress the comparison.
An interval cannot be reconstructed from previous sessions.

At each freeze, block new writes to that window, reconcile producer totals
and persist only the counts needed for comparison. Close readers and remove
its details and staged copies before publishing a preview. Never overwrite
the still-open follow-up window during baseline cleanup. Keep only the
overlap marker permitted by the producer specification. A failed freeze,
clock rollback, missing coverage or missed deadline invalidates the pair.
Check expiry before every read, including cached views. A restore, import or
reset must fence the old authority before replacing files.

Stop closes admission in memory first, including publication in progress.
Disconnect the observer, reject queued operations and invalidate previews.
Persist denial before removing observations, derived data, temporary files
and the decision. Keep owner-authenticated rights requests separate from
measurement access. If denial fails, show unconfirmed withdrawal and offer
retry while blocked. Verify owned readers closed, enumerate the anchored
root again and confirm each removal before clearing recovery state last.
If denial succeeded but removal is uncertain, show deletion pending.
On reopen enforce expiry before access and retry incomplete cleanup.
Keep new reviews and enrollment blocked until cleanup is verified.
Leave only the lock infrastructure and optional prompt preference. Never
claim physical erasure of external copies. A new authority always starts
closed, discards prior pairs and requires fresh confirmation.

## Independent synthetic qualification checks

Run each case on both target filesystems with invented records and two
independent clients. Record build identities, step, observed result and
cleanup status without paths, credentials or candidate output.

| Fault or boundary | Pass condition |
| --- | --- |
| Crash before and after each flush, replacement, denial and removal | Recovery starts closed, including after restoring a complete older copy |
| Second writer, substituted root or lost ownership | No stale admission, measurement, preview or export |
| Stop during publication or queued result commit | No grant or late result survives, ordinary checks finish |
| Oversize event, total budget exhausted or disk full during denial | No partial comparison, failed denial stays visible and retryable |
| Open reader, pending deletion or failed directory barrier | No cleanup success until closure and removal are verified |
| Wrong peer, guest substitution, unexpected device or extra response | No disclosure or credited pass |
| Power interruption on the named storage stack | No automatic resumption, no confirmed deletion followed by readable study data |

The earlier [Python fixture jobs](https://github.com/Rambolarsen/orkworks/actions/runs/52277162575)
passed on macOS 15 and Windows Server 2022. They use temporary SQLite
state and exercise process exits. They supply no native filesystem or VM
qualification. A process exit alone cannot qualify power loss. Keep unsupported targets
blocked. Review the completed manifests and recovery evidence separately
from any approval for real use.

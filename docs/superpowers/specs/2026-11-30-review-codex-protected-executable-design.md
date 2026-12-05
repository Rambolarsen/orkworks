---
type: Design
title: Protect the Codex executable used for review qualification
description: Proposed admin provisioned macOS arm64 executable custody for dormant Taskmaster review qualification.
tags: [orkworks, taskmaster, codex, macos, custody]
status: draft
---

# Protect the Codex executable used for review qualification

[#2353](https://github.com/Rambolarsen/orkworks/issues/2353) needs the code that
runs the version and help probes to come from the executable OrkWorks pinned.
The owner agreed to pursue an installation protected from writes by the
running user. This document proposes the concrete layout, installation
contract and fixture. The owner accepted this design for bounded fixture qualification in [ADR 0132](../../adr/0132-protected-codex-review-executable.md). Runtime implementation remains gated.

This extends the [review capture design](2026-11-22-review-codex-capture-design.md)
and the [isolation evidence contract](2026-11-20-review-codex-isolation-design.md).
The [Stage 4A plan](../plans/2026-11-29-review-codex-native-isolation-custody.md)
continues to own probe limits, evidence liveness, and the Stage 3 join.

## Trust boundary

Use an administrator provisioned, immutable version directory on the local
macOS boot volume. OrkWorks runs as an ordinary user. Trust macOS ownership
enforcement and the administrator who provisions, retains and retires that
directory. A compromised administrator, changed OS mount or kernel, or
tampered sidecar is outside the proof. The expected executable can start
immediately after a direct pathname spawn because the administrator's protocol
keeps the name bound to the checked object for the full observation and launch
interval. The design does not require sole control of a suspended child.

This proof covers executable selection for a known, independently qualified
native artifact. It does not prove the behavior of a binary that merely
reports the expected version or flag. The existing capability owner still
needs evidence for the actual release, model and isolation behavior. On
the first profile it must also establish that the standalone artifact gets
its executable dependencies from the trusted macOS system and that the
fixed probe context cannot introduce user code. Probe the exact two flags
in a clean environment under the approved context policy. The future launcher
owns a separate proof for prepared Start.

Apple distinguishes checking a public pathname twice from controlling who can
change its directory. Its
[secure file guidance](https://developer.apple.com/library/archive/documentation/Security/Conceptual/SecureCodingGuide/Articles/RaceConditions.html)
informs this boundary. XNU's
[signal authorization and resume path](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_sig.c)
also rules out relying on a suspended child as an exclusive approval gate.
A signature or digest can identify content, while directory protection and
the administrator's lifecycle govern the name that the kernel resolves.

## Select, install and retain one exact object

1. Use the single absolute path
   `/Library/OrkWorks/Codex/<sha256>/codex`. The owner-selected digest is
   exactly 64 lowercase hexadecimal characters. A profile selects an exact
   digest from its own independently verified release evidence. The lookup
   constructs this literal path. It never selects a mutable current link,
   searches PATH, or interprets a caller-supplied executable pathname.
2. A trusted administrator obtains the approved stock standalone arm64
   artifact and independently verifies its release provenance and digest.
   Create a new file inside a private root-owned staging directory on the same
   approved volume. Copy and check the bytes there. Never adopt an inode from
   a user-writable directory, since another process may still hold a writable
   descriptor to it. Establish root ownership, directory modes of 0755,
   executable mode of 0555, and no extended ACL on managed entries. Close
   writable handles before publishing. Publish the complete version with a
   same-volume no-replace operation. A pre-existing version may be accepted
   only after validation as an already installed object. It is never repaired
   or overwritten in place.
3. A second release publishes under its own digest. An explicit profile
   selection changes the owner epoch before new qualification. The old
   selection cannot silently follow the newer release. Rollback selects an
   independently verified retained digest and requalifies it. During this
   slice the administrator removes a version only after all consuming
   sidecars and probes have stopped and cleanup is confirmed. Publication
   and retirement never change or reuse a live version's path.
4. Provide no installation mechanism in OrkWorks for this slice. An
   unprovisioned or noncompliant machine reports the dormant profile as
   unavailable. User-installed copies, Homebrew, npm, and a user-writable
   .app cannot enter this path. Ordinary Codex discovery continues to own
   those installations. Any production installer or distribution of Codex
   requires separate packaging and provenance review under the
   [release contract](../../../specs/release-pipeline.md).

## Read and qualify without elevated privileges

Before launch, walk from the OS root using descriptor-relative, no-follow
directory opens. Require root-owned directories with no group or other
write bits and no extended ACL. Treat unreadable or indeterminate ownership,
ACL or mount observations as unavailable. Permit only the OS-controlled boot
volume's normal APFS System/Data relationship. Reject an extra mount,
network/removable filesystem, or mount that ignores ownership. Confirm in
the fixture how this relationship appears on the selected OS. Do not assume
that root ownership alone enforces the policy.

Open the last component with the required no-follow, nonblocking and
close-on-exec flags. Require a regular file, a single hard link, root ownership
and exact mode 0555. Require a thin arm64 `MH_EXECUTE` Mach-O file. Hash at
most 256 MiB from that descriptor and reject an over-limit or changing
file. Compare the digest with the one selected by the independent owner.
Match the descriptor to the protected directory entry, then retain its
device, inode, mode, size, modification and change timestamps. Keep traversed
directory descriptors transient and retain just the executable descriptor
with the qualification evidence. A disagreement between the protected
pathname and the pinned descriptor fails closed before launch.

Launch directly by the protected pathname with literal probe arguments and
the existing bounded process cleanup contract. Recheck the protected
path and retained identity around both probes. Capture and status observe
the same custody and compare the published evidence under the existing
owner fence. Version retirement or an observed mismatch invalidates the
affected evidence. It cannot reappear merely because the same pathname is
visible again. The administrator's stable-name contract, rather than the
before/after comparison, is what excludes replacement during lookup.

## Qualification handoff

1. Before code, record the accepted installation and administrator trust
   decision in an ADR and reconcile Stage 4A's launch seam. Preserve the
   five-resource startup-sealed policy in
   [ADR 0122](../../adr/0122-startup-sealed-codex-custody.md). Reuse the private
   Stage 4A module and capture owner. Add no production installer, worker,
   discovery route, persistence, or alternate ordinary startup.
2. Run a dedicated fixture on an ephemeral macOS arm64 runner. Record OS,
   SDK, APFS mount evidence, effective users and exact fixture source.
   Provision two locally built marker binaries in a test-only root with
   the same volume and permissions. Use administrator access only for
   provisioning, negative setup and cleanup. Run the probe and filesystem
   mutation checks as the unprivileged sidecar user. A
   [macos-15 arm64 runner](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
   is a candidate if it supplies these controls. The existing listener job
   does not execute this fixture.
3. Prove the compliant file runs the expected marker and that the unprivileged
   user cannot write it, change permissions or ACLs, rename or delete it, or
   substitute a parent directory. Prove that a separately provisioned second
   digest can coexist without changing the first. For deliberate noncompliant
   layouts, require denial before any marker runs. Cover ownership, writable
   mode or ACL, link or alias, a disallowed mount observation, unexpected format,
   digest mismatch, bounds, and incomplete publication. Use a native test where
   it can establish the property and a controlled input test for a mount
   variant the runner cannot safely create.
4. After the native installation proof, run the existing Stage 4A probe and
   Stage 3 checks, including five consecutive native passes and cleanup.
   Missing path protection, provenance, or native fixture proof leaves Stage
   4A at Investigate. Reverting dormant source requires no file migration.
   The administrator can remove retained fixture or installation roots after
   proven quiescence.

## Review disposition

**Ready for owner review of the concrete design.** The new dependency is an
administrator who can provision and retain independently verified releases.
An install with a writable ancestor is ineligible. The plan's dominant
uncertainty is whether the normal boot-volume layout and default ACLs satisfy
the selected rules on a supported macOS arm64 host. Verify that before the
dormant Rust runner is built. This design sets no production availability.

## Native protected installation fixture

The owner approved the layout and bounded fixture on 2026-11-30. The
[recorded GitHub Actions job](https://github.com/Rambolarsen/orkworks/actions/runs/46371201335/job/141688178167)
ran on macOS 15.8.2 (24H232), arm64, SDK 15.5. The
[fixture source](https://github.com/Rambolarsen/orkworks/blob/741f5dc9486a239721795352921d07b2947464ae/scripts/qualify-protected-codex-fixture.py)
was checked out at `741f5dc9486a239721795352921d07b2947464ae`.
The fixture saw APFS and `/Library` on the boot Data volume
`/System/Volumes/Data`.

- Two locally built marker executables ran at their own protected digest
  paths. The first retained the same identity and still ran after publishing
  the second. The probes and mutation attempts ran with effective UID 501.
  That runner account belonged to the admin group and used passwordless
  `sudo` for provisioning and cleanup.
- Seven unelevated changes were denied: opening the executable for writing,
  changing its mode or ACL, renaming or deleting it, and renaming either
  its version directory or the managed root.
- Eight noncompliant layouts were refused before launch: group-writable
  parent, extended ACL, non-root ownership, missing file, symlink, FIFO,
  script wrapper, and a different Mach-O binary under the original digest.
  The job confirmed cleanup of the owned installation.

This run establishes the observed permission denials for operations performed
without elevation on the stated platform. The check with a separate fixture
account that lacks administrator and `sudo` access remains open. Any later
native run needs its own authorization. The fixture used a single trusted
provisioner. Concurrent administrator publication, a disallowed mounted volume,
and the maximum file size remain untested. The stock Codex release and probe
context, production source ownership, bounded version/help runner, and the
five Stage 3 capture/status passes remain open.

GitHub recorded one run, at attempt 1. The temporary workflow's attempt guard
applied to reruns of a single workflow run. A new matching push could have
started another run while the workflow was present. The workflow was removed
after the recorded run. The fixture source stays available at the pinned
commit.

## Stock Codex 0.172.0 preflight

Examined the official [Codex 0.172.0 release](https://github.com/openai/codex/releases/tag/rust-v0.172.0).
The release identifies the Apple Silicon archive as asset `785021284`.
The downloaded archive matched the published SHA-256. The single regular
tar entry was streamed for static inspection and hashing. No native process
was started and the temporary download was removed.

| Item | Observed value |
| --- | --- |
| Archive | `codex-aarch64-apple-darwin.tar.gz`, 120,160,776 bytes |
| Archive SHA-256 | `bd121f8abd6b28b3fc476da04a348e25a83e89eda19d39107f68f8e966053092` |
| Executable | Thin arm64 `MH_EXECUTE`, 304,630,320 bytes |
| Executable SHA-256 | `f30a99714dc984876864239ef60563949b1e21421a7c9180422f51fd39186bc6` |
| Existing executable limit | 268,435,456 bytes (256 MiB) |
| Over the limit | 36,194,864 bytes |

The 30 Mach-O load commands contained a code-signature record, the system
dynamic linker, and 14 direct libraries or frameworks under `/usr/lib` or
`/System/Library`. The inspected commands had no rpath or relative
library entry. Static inspection cannot verify the signature, Gatekeeper
assessment or runtime loads. GitHub's attestations endpoint returned 404
for the exact archive digest. The
[tagged release workflow](https://github.com/openai/codex/blob/rust-v0.172.0/.github/workflows/rust-release.yml)
describes signing and notarization on macOS. The tagged
[CLI source](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/tui/src/cli.rs)
declares `--no-daemon` as a long option. Actual help output and isolation
behavior still need their own evidence.

**Disposition: refuse under the accepted limit.** If the owner wants this
release evaluated, the proposed allowance is one ephemeral macOS arm64 job
of at most 15 minutes. It admits only the exact 304,630,320-byte executable
and SHA-256 above, from the pinned archive. The existing 256 MiB rule
continues to apply to all other inputs and production use. Use streaming
inspection without buffering the executable. Record the time and byte
count for hashing outside capture locks before any bigger bound is considered.

Before either probe, require the default macOS signature and execution
assessment to pass, with the Apple Developer ID requirement and OpenAI Team
ID `2DC432GLL2` from the
[official OpenAI signing reference](https://help.openai.com/en/articles/20001159-how-to-add-openai-apps-to-your-macos-application-allowlist).
Provision the verified bytes through the protected fixture layout, verify
the opened file and the directory entry, and keep Gatekeeper and quarantine
policy intact. Require the pinned binary's inspected loader shape and
a clean fixture home and workspace. Deny on missing provenance, assessment
failure, dependency ambiguity or a changed object.

Run one literal `--version` followed by at most one literal `--help`,
with the Stage 4A three-second deadline, 64 KiB per stream and confirmed
cleanup on each attempt. Retain just the parsed version, advertisement,
identity and disposition. Use no ambient Codex, user configuration,
credentials, model calls, or normal Codex session. Run no retries. The job
would establish only stock probe output for this digest. Functional isolation,
selected-model evidence, SessionStart context, and the Stage 3 runner join
remain separate qualification work. The fixture allowance awaits review.

## One-time stock probe attempt

The owner approved one attempt for asset `785021284` and its exact oversized
executable digest. The [macOS fixture](https://github.com/Rambolarsen/orkworks/actions/runs/46376054777/job/141703713392)
ran once at `64dfbb8ea872f696cc9feefa88b384355751ea0a` on macOS 15.8.2
(24H232) arm64 with SDK 15.5. Both pinned SHA-256 values matched. The
unelevated verifier checked the protected boot Data volume and hashed the
304,630,320-byte retained executable in 202 ms. The approved size allowance
applied only to this fixture.

The job stopped at `developer-id-assessment:1` and removed the protected
fixture installation. Gatekeeper and both Codex probes were never reached.
The fixture retained the exit category and no signing stderr.

Offline inspection of the exact archive found a non-ad-hoc CodeDirectory
with OpenAI Team ID `2DC432GLL2` and an embedded CMS certificate identifying
OpenAI OpCo, LLC. Embedded certificate metadata alone cannot verify
signature integrity, trust, revocation or notarization.

The [fixture source](https://github.com/Rambolarsen/orkworks/blob/64dfbb8ea872f696cc9feefa88b384355751ea0a/scripts/qualify-stock-codex-fixture.py)
passed literal requirement text to `codesign -R` without Apple's required
leading equals character. This is a fixture invocation error. The run does
not establish whether the correctly invoked Developer ID check would pass.
[Apple's requirement documentation](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements/)
shows the literal form. Any separately approved attempt must pass the same
complete requirement as an argument beginning with `=anchor apple generic`,
retain bounded failure categories, and still require Gatekeeper acceptance
before either probe.

The single attempt is spent and its temporary workflow has been removed.
There is no successful stock probe or Stage 3 join evidence from this run.

## Separate standard account follow-up

The owner authorized one eight-minute macOS arm64 attempt with no retries.
[Run 46377067068, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/46377067068/job/141706972539)
used [the pinned fixture](https://github.com/Rambolarsen/orkworks/blob/1f1f0c9dcdb9173b9c5fc9802a02c18dd5037e55/scripts/qualify-protected-codex-standard-account.py)
on macOS 15.8.2 (24H232), arm64, SDK 15.5. The earlier push encountered a
plans index merge conflict and did not schedule the fixture. The resolved
merge triggered the job once.

Directory Services returned `eDSPermissionError` (-14120) when the runner
attempted to set `GeneratedUID` on the temporary standard account. The run
stopped before checking the new account's sudo policy, provisioning a marker
under `/Library/OrkWorks`, or launching the worker. The fixture registered an
account deletion callback before setting attributes. The job retained no
separate confirmation of account cleanup. The runner was ephemeral.

This attempt supplies no separate-account qualification. The earlier marker
observations remain bounded to the original runner account. The authorization
is spent and the temporary workflow and script were removed. A future proposal
needs a supported way to select an account without admin or sudo access and
must get separate run approval.

### Proposed follow-up using an existing standard account

Use a named disposable macOS arm64 host with an existing local account set up
as Standard through [macOS Users & Groups](https://support.apple.com/guide/mac-help/mchl3e281fc9/mac).
Select the host and review the exact fixture before approving a new run.
The hosted runner image used for the previous run has no verified standard
account for this fixture. The Windows planning host cannot run it.
The [fixture candidate](https://github.com/Rambolarsen/orkworks/blob/805dd03957e36dd6f8cec6d421750e9a8a021b86/scripts/qualify-protected-codex-standard-account.py)
requires the exact host name, the existing Standard account's short name,
and the full approved fixture commit. It compares the running script with
that commit and records both the commit and file digest.

- Before provisioning a marker, record the OS, SDK and fixture commit. Verify
  that the worker and provisioner are distinct, that the worker has no admin
  or wheel membership, and that the host's sudo policy explicitly denies the
  worker. Verify the worker's real and effective IDs after entering that
  account. An inconclusive lookup ends the run before executable setup.
- As a positive control, the worker creates and removes a file in its own
  disposable directory. Run the original protected marker launch and seven
  mutation denials under those same worker credentials. Use the previously
  checked protected path and a locally built marker with the existing file
  identity and digest checks.
- Allow one invocation on the named host, at most eight minutes, and no retries.
  The administrator provisions and removes only the fixture installation and
  scratch files after worker completion is confirmed. An inconclusive worker
  exit retains those paths pending confirmed quiescence. Record cleanup and
  coarse outcomes. The fixture does not
  create or modify accounts, run stock Codex, or use a public PR job to reach
  the named host.

### Hosted Standard account follow-up

The owner approved one eight-minute hosted macOS arm64 run using
`sysadminctl`, with no retries.
[Run 46416310559, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/46416310559/job/141839769323)
ran [the pinned fixture](https://github.com/Rambolarsen/orkworks/blob/708ebedd36785e1adca38f57c17e3e3b29af9baa/scripts/qualify-protected-codex-hosted-account.py)
on macOS 15.8.2 (24H232), arm64, SDK 15.5.

The fixture progressed through account creation, account record validation,
and its disabled secure token check. It stopped at the `sudo` policy check:
the expected explicit denial was not confirmed. The fixture retained neither
the policy command's exit status nor its response. The result leaves the
worker's sudo access undetermined. The account removal check also failed to
confirm cleanup. The runner was ephemeral.

The worker did not start. The fixture did not create the protected
installation or run the marker or seven mutation checks. Separate-account
qualification remains open. The run allowance is spent and the temporary
workflow and fixture were removed. A later proposal needs independently
verified account policy and cleanup checks and separate approval.

The retired hosted fixture required sudo to exit 1 with a denial message.
[Apple's sudo policy listing](https://github.com/apple-oss-distributions/sudo/blob/main/sudo/plugins/sudoers/parse.c#L917-L932)
can report that the account has no privileges while completing the query
[with exit 0](https://github.com/apple-oss-distributions/sudo/blob/main/sudo/src/sudo.c#L1206-L1229).
The existing-account fixture now checks for that status and the exact denial
for the selected account and host. The hosted run supplied too little output
to determine whether this explains its result. A future hosted fixture can
record the status and a fixed denial, privileges, or unexpected classification
without retaining raw policy output.

### Proposed hosted account lifecycle check

Use one separately approved first-attempt hosted macOS 15 arm64 job, at most
eight minutes with no retries. Pin the reviewed commit and the archived
account-creation procedure. The candidate lives at
`scripts/qualify-protected-codex-hosted-account-lifecycle.py`. The job
creates one temporary Standard account, confirms secure token absence and
the exact sudo policy denial, and runs the account identity and writable-home
control. It then attempts removal once and checks the local directory,
account name, UID and scratch home. Retain exit status and coarse results.
An unconfirmed worker or removal result stops the experiment and retains
scratch until the ephemeral runner is disposed. This run covers account
setup and removal only. The protected marker and mutation checks require
a later independently approved run.

### Hosted account lifecycle result

The owner approved one eight-minute run with no retries.
[Run 46482535717, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/46482535717/job/142073393196)
ran [the pinned lifecycle fixture](https://github.com/Rambolarsen/orkworks/blob/5a657d5da8321b20e3c835fe9daf33ec0baa36d3/scripts/qualify-protected-codex-hosted-account-lifecycle.py)
at trigger commit `7a60269966411eedea4f2af91e7990fe20a27ba5` on macOS 15.8.2 (24H232), arm64, SDK 15.5.

The account provisioning and secure token checks completed. The policy query
returned `sudo_exit=0 sudo_policy=denied`, confirming the intended denial
from the selected host's policy. The parent then exceeded the worker's
20-second timeout. After the timeout, the worker logged UID 502 and GID 20,
then failed to create the positive-control file because the configured home
directory did not exist. The retained logs do not establish why the worker
took longer than its deadline.

The parent retained scratch because worker completion was unconfirmed. It
did not attempt account removal. The host was ephemeral. This run confirms
the sudo policy observation and the worker's reported credentials. It leaves
the writable-home control and account removal unverified. No protected marker
or filesystem mutation check ran. The allowance is spent and the temporary
trigger was removed.

### Proposed hosted worker scratch check

For one separately approved hosted macOS 15 arm64 job, retain the
eight-minute limit and zero retries. The revised account-only candidate
reuses the [pinned Standard-account worker](https://github.com/Rambolarsen/orkworks/blob/805dd03957e36dd6f8cec6d421750e9a8a021b86/scripts/qualify-protected-codex-standard-account.py)
without a marker digest. The worker creates and removes a private scratch
directory under the system temporary directory. The configured account home
remains an independent check during removal. Allow 45 seconds for the
worker wrapper to start and finish within the same job limit. The prior log
showed output after 20 seconds and did not establish the reason for the delay.
The parent captures both streams and requires exit 0, the exact credentials
and scratch results, and empty stderr before attempting account removal.
An unconfirmed worker or removal result retains scratch pending runner
disposal. Publish only coarse outcomes. This proposal covers account
qualification only.

### Hosted worker scratch result

[Run 46493297160, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/46493297160/job/142111342308)
ran the [approved fixture](https://github.com/Rambolarsen/orkworks/blob/44484b153cb6dd07f03398f60718ee1fc76e448f/scripts/qualify-protected-codex-hosted-account-lifecycle.py)
on macOS 15.8.2 (24H232), arm64, SDK 15.5. The fixture verified the approved
commit and file digest. One job ran within the eight-minute limit.

The account policy query returned exit 0 with the exact sudo denial. The
worker exited 0 and supplied the required credentials and scratch results
within 45 seconds. The positive control created and removed the worker's
private directory.

The deletion command ran once and returned exit 0. The local directory
listing and the home-path check reported absence. The immediately following
POSIX name and UID lookups both returned records. Those observations leave
account removal unconfirmed and do not establish whether the disagreement
would clear. The fixture retained its own scratch and the hosted job failed.
No protected executable was installed. The temporary workflow was retired.

### Proposed hosted removal observation

Use one separately approved hosted macOS 15 arm64 account-only job with the
same eight-minute limit and zero retries. Keep the worker and its deadline
unchanged. After the single deletion, sample the local directory, POSIX
name and UID lookups, and account home immediately. If deletion succeeded,
the local directory and home show absence, and POSIX still resolves the
name or UID, sample those same read-only checks again. Schedule at most
six observations at 0, 5, 15, 30, 60, and 120 seconds after the deletion
returns. Record the elapsed time and coarse presence values.

Finish successfully as soon as all four checks show absence. Stop with
cleanup unconfirmed on deletion failure, a present or indeterminate local
record, a remaining home, or disagreement at the final sample. Each
observation uses read-only lookups. This fixture continues to cover
account qualification only.

### Hosted removal observation result

[Run 46495998828, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/46495998828/job/142120953852)
ran the [approved account-only fixture](https://github.com/Rambolarsen/orkworks/blob/5b9da8c60ea93177dac78ffb5d1ce3b8d03b7013/scripts/qualify-protected-codex-hosted-account-lifecycle.py)
on macOS 15.8.2 (24H232), arm64, SDK 15.5. The fixture verified the approved
commit and file digest. The policy query and worker credential and scratch
checks passed. The deletion command ran once and returned exit 0.

The local directory and home checks showed absence in all six observations,
at 0.0, 5.1, 15.1, 30.1, 60.3, and 120.1 seconds after deletion returned.
POSIX continued to resolve both the account name and UID in every sample.
The fixture did not distinguish what record POSIX returned or what caused
the disagreement. Account removal remains unconfirmed. The job failed and
the fixture retained its scratch on the ephemeral runner. The allowance is
spent and the temporary workflow was retired.

### Proposed separate-process lookup diagnostic

Use one separately approved hosted macOS 15 arm64 account-only job with an
eight-minute limit and zero retries. Keep one deletion and the same six
scheduled observations. At each sample, compare POSIX name and UID results
from the original process with results from a fresh Python process bounded
to ten seconds. Match the account name, UID, primary GID, normalized home
path and shell against the fixture's verified identity. Retain elapsed time
and labels for absence, matching fields, a different record, or an unavailable
lookup. Pass the comparison fields to the child over stdin and retain no
record values or raw child output.

Confirm cleanup only when the local directory, home and both POSIX views
show absence. Stop on a different POSIX record, an unavailable lookup, a
failed deletion, a present or indeterminate local record, a remaining home,
or an unresolved final sample. This run covers account evidence only. The
protected executable remains unqualified.

### Hosted separate-process lookup result

[Run 46500101490, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/46500101490/job/142135466108)
ran the [approved fixture](https://github.com/Rambolarsen/orkworks/blob/9a71889e6d64658f4345aa9ad0a9730f98c49c80/scripts/qualify-protected-codex-hosted-account-lifecycle.py)
on macOS 15.8.2 (24H232), arm64, SDK 15.5. The script verified its commit
and file digest. The policy denial, worker credentials and private scratch
checks passed. The single deletion returned exit 0.

All six observations showed an absent local directory record and account home.
The original process resolved both the name and UID to fields matching the
fixture account in every sample. Each newly launched process reported both
lookups absent. The observations finished at 0.2, 5.3, 15.4, 30.4, 60.3 and
120.3 seconds after deletion returned. The disagreement was specific to the
processes used in this run. Its underlying mechanism remains unknown.

The approved criterion required both POSIX views to show absence. The fixture
therefore failed, retained scratch and left cleanup unconfirmed. No protected
executable was installed. The runner was ephemeral, the run allowance is spent
and the one-shot workflow was retired.

### Approved post-exit cleanup criterion and proposed fixture

The owner approved confirming cleanup in a fresh verifier after the
account-managing process exits. The controller verifies the pinned source
and hands a private scratch directory to the manager. The manager checks
account identity and sudo policy, then waits for the worker to finish.
Before one deletion, a separate read-only process must match the fixture
by POSIX name and UID. The manager also checks the current local directory
record. After deletion it exits with the bound UID receipt.

The controller requires a successful manager exit and validates the receipt
before starting the verifier. It hands the bound home path and UID to the
verifier over stdin. The fresh verifier must exit successfully and report
absence in the local directory, at the home path, and in both POSIX lookups.
A failed or timed-out phase or an inconclusive result leaves cleanup
unconfirmed and retains scratch on the ephemeral runner.

Use one separately approved hosted macOS 15 arm64 account-only job, capped
at eight minutes with zero retries. The manager gets 180 seconds. The
pre-deletion lookup process and the post-exit verifier each get ten seconds.
Retain only coarse results. Protected executable qualification remains
a separate step.

### Hosted post-exit cleanup result

[Run 46592983097, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/46592983097/job/142455123428)
ran the [approved account-only fixture](https://github.com/Rambolarsen/orkworks/blob/2117bf7035fafc13b7b5ea5e0bca9caf205d88b1/scripts/qualify-protected-codex-hosted-account-lifecycle.py)
on macOS 15.8.2 (24H232), arm64, SDK 15.5. The script verified its commit
and file digest. One job finished successfully in 50 seconds.

The sudo query confirmed denial. The Standard worker exited successfully
with the expected credentials and private scratch proof. A fresh POSIX
lookup and the current local directory record matched the fixture before
its one deletion, which returned exit 0. The controller observed a
successful manager exit and validated its receipt before starting the
verifier. The verifier exited 0 and confirmed the local directory record,
home path, POSIX name and POSIX UID were all absent. The controller
removed its scratch and reported confirmed removal.

This qualifies the hosted account lifecycle under the approved post-exit
criterion on the recorded runner. The account-only allowance is spent
and its workflow was retired. The separately approved Standard worker
marker and mutation checks are documented in the
[hosted protected marker result](#hosted-protected-marker-result).

## Hosted protected marker check

A separate approval covers one first-attempt GitHub-hosted macOS 15 arm64
job with an eight-minute cap and zero retries. The approved commit must
contain the fixture source. The job first checks a new Standard account's
real and effective credentials, sudo policy, and ability to create and
remove worker-owned scratch. It requires the protected root and its
fixture rename target to be absent before provisioning.

The manager compiles one local marker that prints `marker-A` and the
descriptor inspection helper. It uses the
[pinned Standard worker and provisioner](https://github.com/Rambolarsen/orkworks/blob/805dd03957e36dd6f8cec6d421750e9a8a021b86/scripts/qualify-protected-codex-standard-account.py)
with the
[pinned descriptor checks](https://github.com/Rambolarsen/orkworks/blob/741f5dc9486a239721795352921d07b2947464ae/scripts/qualify-protected-codex-fixture.py).
The worker must launch the exact protected marker once and confirm
denials for opening the executable for writing, changing its mode,
editing its ACL, renaming or deleting it, and replacing the version
directory or managed root. The receipt records the validated APFS boot
mount seen at `/Library` and the compiled marker's SHA-256. The manager
requires every receipt and a successful worker exit before removing the
marker and its fixture-owned directories. An unconfirmed marker worker
exit or receipt leaves the installation, account, and scratch on the
ephemeral runner.

After confirmed installation cleanup, the manager verifies the account
still matches the original identity, deletes it once, and exits. A fresh
process must confirm the absence of the local Directory Services record,
configured home, POSIX name, and original numeric UID.

## Hosted protected marker result

[Run 46595467151, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/46595467151/job/142463363813)
used [fixture `8ff338cd`](https://github.com/Rambolarsen/orkworks/blob/8ff338cd3329dc603f12cd4b49ed9ae4974dcae9/scripts/qualify-protected-codex-hosted-account-lifecycle.py)
at trigger commit `363c8349962719d9b78cf3d32261874b6160813c`. One macOS 15.8.2 (24H232)
arm64 job with SDK 15.5 completed in 52 seconds. The fixture verified
its source commit and reported source SHA-256
`2d96c86d3cdbb6e3a5d55831f9e4ae0dede06dcbaf515377a9fc2ed6b6782479`.

The Standard worker ran with UID 502 and GID 20, passed its private
scratch control, and had sudo denied. It launched the protected marker
once and confirmed all seven mutation denials. The reported APFS boot
volume was `/System/Volumes/Data`, and the marker SHA-256 was
`7added6248b2d6adcc981e4caa9f995ce838e55543574b9a86ee9c6155f14dbf`.

The manager confirmed protected installation removal before deleting the
identity-checked account once. After its successful exit, the fresh
verifier confirmed the local record, home, POSIX name and POSIX UID were
all absent. The temporary workflow was retired. This evidence covers the
synthetic marker and Standard account on the observed runner. Stock
Codex qualification and the Stage 3 capture/status join remain separate.

## Corrected stock probe attempt

The owner approved one corrected run for the same pinned artifact. The
[macOS job](https://github.com/Rambolarsen/orkworks/actions/runs/46377293341/job/141707706353)
ran once at `1afcc980463bb30937f119d6bb091fdec4a4e6f3` on macOS 15.8.2
(24H232) arm64 with SDK 15.5. Both digests matched. Hashing the retained
304,630,320-byte executable took 461 ms. The corrected strict Apple
Developer ID and OpenAI team requirement passed.

`spctl --assess --type execute` returned 3 with
`standalone-assessment-unsupported`. It reported valid code that did
not appear to be an app. The protected installation was removed without
running either Codex probe. The run establishes the Developer ID check
for these bytes. It supplies no positive notarization, Gatekeeper launch
or stock probe result. The one-time workflow was retired.

[Apple's testing guidance](https://developer.apple.com/forums/thread/130560)
describes checking notarization of signed code outside an app bundle.
Apple also explains why
[standalone binaries cannot have tickets stapled directly](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow).

For one separately approved fixture, keep the same bytes, strict Developer
ID check, protected path, limits and cleanup. Use the following check in
place of the unsupported app assessment:

```text
/usr/bin/codesign --verify --strict -R '=notarized' --check-notarization <protected-executable>
```

Require success before either literal probe. Preserve macOS security
settings and the production size limit. This check supplies notarization
evidence only. Record actual probe exit and cleanup separately. The broader
Gatekeeper launch, functional isolation, native profile, SessionStart and
Stage 3 join criteria remain distinct.

## Standalone notarization attempt

The owner approved one fixture with Apple's standalone notarization check.
The [macOS job](https://github.com/Rambolarsen/orkworks/actions/runs/46378135952/job/141710458481)
ran once at `11df0c23fd444a5d3985b18f205be88c633a3dd0`, on macOS 15.8.2
(24H232) arm64 with SDK 15.5. Both digests matched. The protected 304,630,320-byte
file hashed in 373 ms. Strict OpenAI Developer ID, the exact standalone
notarization check, and 14 platform library references passed.

`--version` returned success within the fixture's deadline and output caps.
The fixture confirmed process group cleanup and rechecked file identity
before examining its output. It denied the result as
`version-record-unexpected` because it requires one exact stdout record and
empty stderr. It retained neither stream, so no exact record or mismatch
reason is established. `--help` did not run. The protected installation
was removed, and the single-use workflow was retired.

The [tagged Codex startup source](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/arg0/src/lib.rs)
shows a plausible fixture interaction. Its release build refuses to create
helper aliases when Codex home is under Rust's system temporary root, and
then warns on stderr while continuing. The fixture creates its isolated
home under Python's default temporary directory and requires stderr to be
empty. This source evidence informs the next test. It does not identify the
unretained bytes or prove the reason for this denial.

For a separately approved attempt, create a fresh private temporary home
and workspace under the ephemeral runner account's home, outside the
OS temporary root, and remove them at close. Keep the same protected
executable, signature, notarization, deadlines and strict version grammar.
On version mismatch retain only byte counts and fixed labels identifying
whether stdout is the exact expected record and whether stderr is empty,
contains the known alias warning, or contains other bytes. Retain no raw
output or user path. This attempt would test the fixture home hypothesis
without widening accepted version or warning behavior.

The observed signature and notarization apply to this exact binary. General
Gatekeeper compatibility, version parsing, isolation advertisement, the
native profile and the Stage 3 join remain open.

## Private-home stock probe result

The owner approved one attempt with a fresh private home outside the OS
temporary directory. The
[native job](https://github.com/Rambolarsen/orkworks/actions/runs/46394682055/job/141765560459)
passed at `a83de04ebd469166be8dafa3d4006cbd18651f58` on macOS 15.8.2
(24H232) arm64, SDK 15.5. The
[pinned fixture](https://github.com/Rambolarsen/orkworks/blob/a83de04ebd469166be8dafa3d4006cbd18651f58/scripts/qualify-stock-codex-fixture.py)
confirmed the fresh home was outside the system temporary root. Both
artifact digests matched. Hashing the protected 304,630,320-byte executable
took 289 ms. Strict OpenAI Developer ID, exact standalone notarization and
14 platform-library references passed.

- One `--version` run yielded the exact accepted version record for
  `0.172.0` with empty stderr.
- One `--help` run yielded the exact `--no-daemon` option. The fixture
  classified it as `Advertised`.
- Both runs passed the three-second deadline and 64 KiB per-stream cap,
  their process groups were gone afterward, and the retained file and
  directory entry agreed before and after each probe. The protected
  installation was removed and fixture cleanup passed. No raw probe output
  was retained. The one-time workflow was removed.

This supports the fixture-home hypothesis. It does not retroactively identify
output from the earlier failed version check. The result binds only these
bytes and this probe context. The 256 MiB production cap remains in effect.
General Gatekeeper compatibility, independent selected-model and functional
isolation evidence, SessionStart context, dormant Rust integration, and
the Stage 3 capture/status qualification remain separate gates.

## Stock Codex 0.160.0 preflight

The official [Codex 0.160.0 release](https://github.com/openai/codex/releases/tag/rust-v0.160.0)
supplies an Apple Silicon candidate within the accepted 256 MiB bound.
Static inspection verified the downloaded archive against the published
SHA-256 and streamed its sole regular entry for hashing and Mach-O checks.

| Item | Observed value |
| --- | --- |
| GitHub release asset | `604061152`, `codex-aarch64-apple-darwin.tar.gz`, 95,893,648 bytes |
| Archive SHA-256 | `07c3c7ca376a8f791115342f53138dda37e97cfa29b8125d0652d93784894b5d` |
| Executable | Thin arm64 `MH_EXECUTE`, 241,555,024 bytes |
| Executable SHA-256 | `112fae7a5a1223e673c8a1791d32338f37df8b527ff1159bb8adac6c4dbf1b4b` |
| Margin below 256 MiB | 26,880,432 bytes |

The 31 load commands include a signature record, `/usr/lib/dyld`, and
15 library or framework references under `/usr/lib` or
`/System/Library`. No rpath or relative library reference appeared.
The [tagged CLI source](https://github.com/openai/codex/blob/a956835d020762cb2b570053af06f643a11c0ecc/codex-rs/tui/src/cli.rs)
declares `--no-daemon`. The static inspection did not execute the binary.
The temporary archive was removed. This leaves signature, notarization,
live probe output, and functional isolation open for these bytes.

### Hosted Standard-user stock probes

Use the verified 0.160.0 asset for a single, separately approved
GitHub-hosted macOS 15 arm64 job. Bound it to the reviewed fixture commit,
eight minutes, and zero retries. Reuse the
[Standard account admission and post-exit verification](#hosted-protected-marker-result)
and the [private-home probe contract](#private-home-stock-probe-result).
Keep the 256 MiB executable bound.

1. Confirm the fresh account's credentials, explicit sudo denial, and
   scratch access before provisioning. Verify archive and executable
   size and digest. Require the protected root to be vacant. Use the
   administrator account for the sudo policy query, provisioning, and cleanup.
2. As that Standard user, require the protected descriptor, path, and
   selected digest to agree. Require strict OpenAI Developer ID and exact
   standalone notarization, and the expected platform loader profile
   before either probe. Use an empty fixture workspace and a private
   worker-owned probe home outside the system temporary tree. Pass the
   fixed fixture environment with null stdin.
3. Run one literal `--version`. Only after the exact `codex-cli 0.160.0`
   record and empty stderr, run one literal `--help` and require exact
   `--no-daemon` advertisement. Recheck the protected identity around
   each probe. Keep the three-second deadline, 64 KiB per stream, and
   process-group disappearance check. Record the digests, private-home
   and identity checks, parsed version, advertisement, and cleanup
   disposition.
4. After confirmed worker and probe exit, remove the protected
   installation and fixture scratch. Delete the identity-checked account
   once and confirm its local record, configured home, POSIX name, and
   POSIX UID are absent in a fresh process after the manager exits.
   Leave the fixture on the ephemeral runner if worker or probe cleanup
   is uncertain. Retire the workflow after the single attempt.

The [hosted in-limit stock probe result](#hosted-in-limit-stock-probe-result)
records the bounded probes and cleanup for the selected artifact.

## Stock candidates within the executable limit

The comparison used the official Apple Silicon standalone release archives.
The size screen reads the executable member's tar header. The 0.165.0 Cargo and
0.166.0 Bazel archives were also downloaded in full, checked against their
published archive digests and streamed for executable inspection. The
temporary downloads were removed.

| Release and build | Executable bytes | Margin against the 256 MiB limit |
| --- | ---: | ---: |
| [0.160.0 Cargo](https://github.com/openai/codex/releases/expanded_assets/rust-v0.160.0) | 241,555,024 | 26,880,432 bytes under |
| [0.165.0 Cargo](https://github.com/openai/codex/releases/expanded_assets/rust-v0.165.0) | 261,834,624 | 6,600,832 bytes under |
| [0.166.0 Cargo](https://github.com/openai/codex/releases/expanded_assets/rust-v0.166.0) | 268,972,064 | 536,608 bytes over |
| [0.166.0 Bazel](https://github.com/openai/codex/releases/expanded_assets/rust-v0.166.0) | 260,205,984 | 8,229,472 bytes under |
| [0.172.0 Cargo](https://github.com/openai/codex/releases/expanded_assets/rust-v0.172.0) | 304,630,320 | 36,194,864 bytes over |

The intervening standard archives for releases 0.167.0 through 0.171.0
also exceeded the limit. The 0.166.0 build workflow
[identifies the Bazel assets as opt-in](https://github.com/openai/codex/blob/rust-v0.166.0/.github/workflows/rust-release.yml#L70-L74).
The 0.165.0 Cargo build is the newest in-limit standard archive examined.
It uses the same artifact type as 0.160.0, which has more size headroom and
the completed hosted stock probe. The 0.166.0 Bazel build is a newer opt-in
alternative. The owner selects the exact artifact for qualification.

| Pinned evidence | 0.165.0 Cargo | 0.166.0 Bazel |
| --- | --- | --- |
| GitHub asset ID | `682722085` | `689702487` |
| Archive bytes | 102,366,249 | 105,212,282 |
| Archive SHA-256 | `78ea9c178d2dc8fde71d6494df3b9eab902fd6d6de0a84e65234220d93bb6144` | `7d2a65f57ec0e1187027815e85d9ab97855a94ab6f9b9fe0efd46e37301ea3a0` |
| Executable SHA-256 | `a45099154d7fb4a5ed8a56f40966a95deb938e508bab23e6985035c709e9a85a` | `f880dcbd259ee977260c9ef9cd502fc3dd07b7b6948d78340c1203f7977cb0a2` |

Both archives contained one thin arm64 `MH_EXECUTE` executable. Static
inspection found `/usr/lib/dyld`, 14 direct system dependencies, no rpath
entries and the embedded team field `2DC432GLL2`. Their dependency lists
differ. The
[pinned 0.165.0 CLI source](https://github.com/openai/codex/blob/360319d8dee62d87e2d59fc0c21805d79519cfed/codex-rs/tui/src/cli.rs#L79-L81)
declares `--no-daemon`. These static observations leave signature,
standalone notarization and the actual probe output pending.

After independent selection of the exact artifact, prepare a pinned native
fixture for separate run approval. Use the accepted 256 MiB bound, protected
layout, signature and standalone notarization checks, and the private home
outside the system temporary directory from the earlier stock probe.
The existing deadlines, stream limits, exact `--version` and `--help`
checks, and cleanup criteria govern the run. The five native Stage 3
capture/status passes remain a separate verification step.

## Hosted in-limit stock probe result

[Run 46660581934, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/46660581934/job/142688721427)
used the [pinned stock fixture](https://github.com/Rambolarsen/orkworks/blob/1378637a461bd5bedb36fcc2b8ff6868fbf2811d/scripts/qualify-protected-codex-hosted-stock.py)
at trigger commit `ea9f80c3c7b83e85d29442607d01804c8535b442`. Fixture commit
`1378637a` fetched the pinned archive by release asset ID. The controller
reported source SHA-256
`9f8a465f96621ca4b5ed256822881067befef408a83d45a3d69a61f74a37f03f`.
One macOS 15.8.2 (24H232) arm64 job with SDK 15.5 completed in 52 seconds. It verified the archive
and executable digests of the selected Codex 0.160.0 Cargo asset
`604061152`. The 241,555,024-byte executable met the 256 MiB limit and
took 164 ms to hash on the protected APFS boot Data volume.

The account policy denied sudo, and the Standard worker reported UID 502
and GID 20 and passed its scratch control. The exact worker receipt
confirmed the private home outside system temp, strict OpenAI Developer
ID, standalone notarization, 15 platform library references, and
protected identity rechecks. One `--version` produced the accepted
`codex-cli 0.160.0` record. One subsequent `--help` returned the required
`--no-daemon` advertisement. Both probes met the three-second deadline
and 64 KiB per-stream cap, and both process groups were confirmed gone.

The manager confirmed installation and probe scratch cleanup before one
identity-checked account deletion. After the manager exited, a fresh
process confirmed that the local record, configured home, POSIX name and
UID were absent. The one-time workflow
was retired.

This evidence applies to the exact artifact and probe context in this
run. Independent functional isolation, selected-model capability,
SessionStart context, and the five consecutive native Stage 3
capture/status passes remain open.

## Proposed native startup isolation check

Use the same [qualified Codex 0.160.0 artifact](#hosted-in-limit-stock-probe-result)
and protected installation to check one behavioral question. With a live
local app server available, does an interactive launch with
`--no-daemon` reach sign-in without contacting that server?

In the pinned upstream source, `--no-daemon` excludes daemon reuse.
Ordinary startup probes the default socket and can fall back to embedded
mode. A successful control therefore needs a completed backend request.
[Daemon exclusion](https://github.com/openai/codex/blob/a956835d020762cb2b570053af06f643a11c0ecc/codex-rs/tui/src/daemon_startup.rs#L25-L52),
[default socket probe](https://github.com/openai/codex/blob/a956835d020762cb2b570053af06f643a11c0ecc/codex-rs/tui/src/startup_orchestration.rs#L302-L315),
[embedded fallback](https://github.com/openai/codex/blob/a956835d020762cb2b570053af06f643a11c0ecc/codex-rs/tui/src/lib.rs#L551-L607).

The TUI can render an early welcome banner before the backend completes
startup. It reads the backend account without requesting token refresh
before rendering the login choices.
[Onboarding order](https://github.com/openai/codex/blob/a956835d020762cb2b570053af06f643a11c0ecc/codex-rs/tui/src/lib.rs#L1259-L1316),
[account read](https://github.com/openai/codex/blob/a956835d020762cb2b570053af06f643a11c0ecc/codex-rs/tui/src/app_server_session.rs#L720-L739).

1. Use one separately approved, first-attempt hosted macOS 15 arm64 job
   with an eight-minute cap. Reuse the Standard account and private home
   checks, the 256 MiB bound, the exact protected descriptor and digest,
   and the signing and notarization requirements. Start the worker
   with a fresh, short `CODEX_HOME` and empty workspace. Use an identical
   clean environment, terminal setup, and fixture config across both TUI
   launches. Disable daemon auto-start and startup update checks in both,
   and use file-based credential storage with an empty credential store.
   Exclude explicit remotes, profiles, and executor overrides. Stop at
   sign-in before providing credentials, creating a thread, or sending a
   model request.
2. Start one foreground `app-server --listen unix://<fixture-backend>`
   using the same pinned executable under the Standard UID. Place the
   fixture's bounded relay at the
   [default rendezvous](https://github.com/openai/codex/blob/a956835d020762cb2b570053af06f643a11c0ecc/codex-rs/app-server-transport/src/transport/mod.rs#L49-L71),
   `$CODEX_HOME/app-server-control/app-server-control.sock`. The backend
   uses a separate, fixture-owned rendezvous. The
   [physical socket root](https://github.com/openai/codex/blob/a956835d020762cb2b570053af06f643a11c0ecc/codex-rs/uds/src/daemon_directory.rs#L10-L36)
   is `/private/tmp/codex-daemon-<uid>` on the hosted Mac. Require it to
   be absent before startup. Bind the observed socket and its lock to the
   [pinned path derivation](https://github.com/openai/codex/blob/a956835d020762cb2b570053af06f643a11c0ecc/codex-rs/app-server-transport/src/transport/unix_socket.rs#L282-L302).
   Reject foreign paths, unexpected files, or loss of socket identity.
3. Launch the pinned executable once in a PTY with no arguments. Count
   every connection to the default endpoint, including discovery. Require
   the relay to forward a successful `initialize` exchange and a matched
   successful `account/read` request and response on the same TUI session
   connection. The response must indicate no account and
   `requiresOpenaiAuth=true`. Require the TUI to render the post-account
   login choices. A failed connection, fallback, or compatibility-only
   session gives an inconclusive control. Count accepts independently of
   the parser. The initial discovery connection may close before
   upgrading. Inspect bounded WebSocket exchanges over Unix and
   correlate JSON-RPC IDs on the same connection. Cap the relay at 16
   connections and 256 KiB per direction per connection.
4. Keep the same server, socket, and relay alive. Launch the same executable
   once with the sole argument `--no-daemon`. Require the same post-account
   login choices and zero accepts at the default rendezvous from before
   spawn until confirmed process exit and queue drain. Bracket this
   interval with successful local health checks through the relay.
   Complete health traffic outside both measured intervals. Treat
   recorder loss, restart, overflow, or unconfirmed drain as inconclusive.
5. Allow ten seconds for backend readiness and three seconds per health
   check. Bound each TUI startup to 20 seconds and 512 KiB of PTY bytes,
   and each shutdown to five seconds. After the login choices render in
   each PTY, send only the pinned onboarding quit key `q` and require a
   clean exit. Stop the owned foreground listener with its supported
   SIGTERM shutdown. Recheck the protected path and descriptor around
   each launch. Require exact-child reaping and group disappearance.
   Verify both
   socket paths, the physical socket and lock, and fixture scratch are
   removed before the manager deletes the identity-checked account once.
   Check UID, type, and identity before unlinking the known socket or
   lock. Remove the per-UID directory only if it was created during this
   run, is still owned by the worker, and is empty.
   Reuse the fresh post-exit removal verifier. Retain the fixture when
   ownership or settlement is uncertain. Persist classified receipts only
   and retire the workflow after the single attempt.

Before native execution, test the observer with a valid control and
isolated pair, a discovery-only connection, a welcome banner before
account read, a wrong response ID, a failed backend, a late accept, and
recorder loss. Each incomplete case must deny proof. A pass qualifies startup routing for the observed
binary and account context. Selected-model capability, SessionStart,
and the five Stage 3 capture and status passes require separate evidence.
